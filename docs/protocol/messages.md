# Messages

How `akari_core::Account` loads message history into the store's windows and sends
messages. Sources: [Messages](https://docs.discord.food/resources/message) and
[Rate Limits](https://docs.discord.food/topics/rate-limits). Windows themselves are in
[dispatches.md](dispatches.md#message-windows), the request limits in
[rate-limits.md](rate-limits.md).

## Loading history

[List Messages](https://docs.discord.food/resources/message#list-messages):
`GET /channels/{channel.id}/messages` with `limit` (1–100, default 50) and at most one of
`before`, `after` or `around`. "If multiple are provided, only `around` or `before` is
respected." Without `READ_MESSAGE_HISTORY` the list is empty.

The reference doesn't say how a page is ordered. Discord's bot documentation says "from
newest to oldest", and open-source clients (discord.py-self) and the official client
treat every page that way. Facts Akari relies on, **unverified** beyond that:

- `before=X` gives the newest `limit` messages before X.
- `after=X` gives the *oldest* `limit` messages after X, so paging forward from a
  window's last message leaves no gap.
- `around=X` gives about half the limit on each side of X, and X.

Akari sorts every page by ID itself, so the order Discord uses doesn't matter for
correctness. A message in a page that fails to decode is skipped and logged by ID only.

`Account::load_messages(channel, load)` takes an intent instead of raw IDs, so a window
can't get a hole. The limit is clamped to 1–100. It returns a `LoadReport` with where the
load's time went (rate-limit waits, headers, body, decoding, the host's preparer, the store)
and what became of the page (`outcome`: `Applied`, `Overtaken` or `Outdated`, below), or
`None` when there was nothing to load.

Requests ask for compressed bodies with the official client's
`Accept-Encoding: gzip, deflate, br, zstd`; a page of 50 messages is about 70 KB of JSON
before compression. The 4 MiB body limit applies to the decompressed body.

| `MessageLoad` | Request | Window |
|---|---|---|
| `Latest` | no cursor | Views the channel. If the window is at the present, the page fills it from the old end; a stale window is refreshed (below); otherwise the window is replaced by the page (`MessagesCleared`, then `MessagesLoaded`): "jump to present", unless a newer `Around` load overtook it (below) |
| `Older` | `before` = the window's first message | Older history, `MessagesLoaded`. Past 200 messages the newest are trimmed and `latest` becomes false. Nothing to do without a window |
| `Newer` | `after` = the window's last message | Newer history. Nothing to do without a window or if it is already at the present. A short page means the present is reached, which also ends a stale window's staleness |
| `Around { id }` | `around` = `id` | Views the channel and replaces the window with the page, unless a newer request overtook it (below) |

- A load that ends at the present (`Latest`, `Newer`, the stale refresh) holds live
  messages back while it runs, and adds them after the page. Otherwise a message that
  arrives during the request could land in the window before the messages it follows.
  At most the newest 200 are held. When more arrive and the page doesn't cover the dropped
  ones, the window keeps only the held messages, as if they had been added live past the
  limit (`MessagesTrimmed`, or `MessagesCleared` if all of them were deleted since); the
  dropped ones load again as older history.
- A load whose window was cleared, replaced or evicted while it ran is dropped: the page
  belongs to messages that are no longer there. So is an `Older` or `Newer` page whose
  end of the window was trimmed or deleted meanwhile, since it would leave a gap. Both are
  `Outdated`.
- **The last request places the window.** `Latest` and `Around` loads and
  `Account::supersede_around_loads` (Escape, a mark as read, a send, leaving the channel or
  opening it again during a jump) take a number in the order the host asked for them: from
  `Account::reserve_placing`, passed to `load_messages_placed`, or, without one, when the load
  begins. An `Around` page is dropped (`Overtaken`, or `Outdated` once the newer page has
  replaced the window) when one of them came after it. A `Latest` page that would replace the
  window is dropped while a newer `Around` load is the last request; it still raises the
  channel's newest message, and a stale window it would have replaced stops being at the
  present, as after a failed refresh, so live messages aren't held back should the `Around` load
  fail.
- A page is short if Discord sent fewer entries than the limit; messages skipped because
  they didn't decode still count.
- Edits and deletes that arrive while a page is loading are applied to the page when it
  lands, since it may predate them: a deleted message never comes back. An edit older than
  the page's own version of the message is skipped, as is an update of the message unedited
  when the page has it edited, as live ([below](#live-messages)); the saved text and the text an
  edit ends on (Discord's again after a refusal, or a save taken back) carry the edit time they
  go with, for a message never edited that it is unedited. Only what arrived after a page's own
  load began is applied to it: a load that begins later asks Discord later and has it.
  Reactions are kept the same way ([dispatches.md](dispatches.md#reactions)).
- On an error the window stays as it was, except a stale one (below). A load whose future
  is dropped before its page arrives, e.g. because its task was cancelled, ends the same
  way.

## After a new session

A new session (READY after a failed resume) can have missed anything. Every window is
marked stale (`MessagesStale`): its messages stay, so a UI keeps its scroll position,
and new messages are held back until a refresh. The first READY marks the windows loaded
before it too, since their pages predate the session, but not an empty one that never loaded.
Right after READY, `Account` refreshes every stale window with the latest 100 messages:

- If the page reaches the window (its oldest message is at or before the window's
  newest), the page is the truth from its oldest message onward, and a short one, which reaches
  the channel's start, for the whole window: messages missing from it are
  deleted (`MessageDeleted`), changed ones updated (`MessageUpdated`), missed ones
  inserted (`MessagesLoaded` with the range). The held live messages follow, and the
  window is fresh and at the present again (`MessagesRefreshed`, sent also when the page
  changed nothing, so a UI that shows the catch-up knows it's over).
- If more than 100 messages were missed, the page can't be joined to the window. The
  window keeps its messages, stays stale, and stops being at the present (`latest` false,
  `MessagesStale` again); the UI offers "jump to present", which is a `Latest` load.
- A refresh that fails with a network error or a 5xx is tried again three times, after 1,
  2 and 4 s, so a flaky network right after a reconnect doesn't detach every window. If it
  still fails, or Discord refuses it (4xx), the window detaches the same way, so it doesn't
  hold live messages back forever.
- An empty window takes the page as it is. An empty page (no messages, or no
  `READ_MESSAGE_HISTORY`) leaves the messages and makes the window fresh again.
- A refresh that finishes after another load already refreshed the window changes
  nothing. A page whose load began before the new session is dropped (`Outdated`) when it would
  have brought the window to the present: a refresh, a `Latest` page for a window at the
  present, or a `Newer` page that reached it.
- Older parts of a window aren't re-checked, like the official client, unless the page is
  short.

## A thread's box

The box under a message that started a thread (and under the line about a thread started
without one) needs the thread and its newest message:

- **Which message:** the one with `HAS_THREAD` (1 << 5) whose ID is the thread's: a thread
  started from a message has that message's ID, and the official client looks no further (its
  code, read 2026-10-21). A line about a thread started from an older message has its own ID.
- **The thread** comes as the message's `thread` (history and pins pages, MESSAGE_CREATE, the
  MESSAGE_UPDATE that starts it), THREAD_CREATE or THREAD_LIST_SYNC.
- **The count** starts from `message_count` and, like the official client's, moves by one with
  every MESSAGE_CREATE in the thread but a starter (21) and a forum post's first message (which
  has the post's ID), up to 100,000, and with every delete, never below 0; thread payloads set
  it again. It changes without a channel event: the box's row gets `MessageUpdated`.
- **The newest message** (`Store::latest_message`) comes from THREAD_LIST_SYNC's
  `most_recent_messages`, live messages and the thread's newest page (an empty one, or one
  with only the starter, clears it and the count), newer only, never a starter; an edit
  patches it, deleting it leaves none, and a thread payload naming a newer `last_message_id`
  drops it. It isn't cached.

## Replies

A reply (type 19) and a context-menu command's result (23) name the message they answer in
`message_reference` and may carry it as `referenced_message`: the message, `null` for a deleted
one, or no key when Discord didn't fetch it ([models.md](models.md)). The store keeps those
messages apart from the replies, as the official client's ReferencedMessageStore does (module
9842; from the code read of canary 671549, not observed): a reply's record has only its reference (`Message::replied_to`), and
`Store::reply_target(channel, target)` answers `Loaded(ReplyPreview)`, `Deleted` or `NotLoaded`.

- A reply that arrives, live or on a page, sets its target: `Loaded` from the message sent
  along, `Deleted` for `null`; without the key, `Loaded` from the window's copy if the window
  has the message, else the target stays what it was and is `NotLoaded` when new.
- Any message that arrives whole (a page, MESSAGE_CREATE) and is a target some reply named
  becomes `Loaded` with its current content, so "not loaded" ends as soon as a load brings it.
- MESSAGE_UPDATE patches a `Loaded` target, in the window or not, unless it's older than the
  target's edit ([live messages](#live-messages)); MESSAGE_DELETE and MESSAGE_DELETE_BULK make
  a known target `Deleted`, as does a refresh whose page lacks a row within its range. What
  happens to a target while a page or a thread's starter's fetch runs is put over what it
  brings, as for a page's messages, whichever channel the target is in.
- `ReplyTargetChanged { channel_id, target_id }` says the answer changed; the IDs are the
  target's. Every reply to it reads the same answer.
- `ReplyPreview` is what the one-line preview needs: the author (the member's name and color
  are looked up by the ID in the target's guild, unless `webhook`), `kind` (system kinds have
  their own wording, 20 and 23 are a command's result), `content`, `edited`, `flags` (voice
  message, 1 << 13; [Components V2](#components-v2), 1 << 15, whose preview reads "Click to
  see message"), `has_attachments`, `has_embeds`, `has_sticker` and `forwarded`. Whether
  an embed stands for the content's one link isn't in it: that needs the markdown, and the
  message itself when the window has it. The `interaction` the official client reads for
  "Click to see command" isn't modeled.
- The official client keeps 100 targets a channel, least recently used first out. Akari keeps
  100 a channel by when a reply or the message last fed them, *and besides them every target a
  reply the store holds names* (a window's row, a held message, the outbox, a thread's
  starter) *and the one held for the channel's pending reply* (below), so a line never falls
  back to "not loaded" under its reader. A channel's targets go
  with the channel, and with its window unless another window's reply names them. A new
  session keeps them (the official client drops them all); the refresh brings them again.
- The preview's "@": `Store::reply_mentions_author(&reply)`, which is
  `Message::mentions_user(author)` on the reply for the loaded target's author.
  Discord puts the author into a pinging reply's `mentions`; the official client shows the "@"
  whenever they are there, also for a mention typed into the text.
- Other kinds with a reference (a pin's line, "started a thread", a crosspost, a forward) have
  no target.

### Sending a reply

Every wire shape here is from the code read of canary 671549 (module 138399 `_sendMessage`,
963852 `createMessage`), not observed.

`Account::send_message` and `queue_message` take `reply: Option<ReplyTo { message, mention }>`.
A reply is the ordinary `POST /channels/{channel_id}/messages` with two more fields, between
`tts` and `flags` as the official client orders them:

```json
{
  "content": "hello",
  "nonce": "1213141516171819200",
  "tts": false,
  "message_reference": {
    "guild_id": "200000000000000001",
    "channel_id": "300000000000000002",
    "message_id": "400000000000000003"
  },
  "flags": 0
}
```

- `message_reference` has exactly these three fields. `guild_id` is left out in DMs and group
  DMs; `channel_id` is the channel the reply goes to (a thread's own ID inside a thread). The
  official client sends no `type` (the server's default is 0, a reply; 1 is a forward) and no
  `fail_if_not_exists`, which occurs nowhere in its bundle, so the server's default applies.
- **The ping on**: no `allowed_mentions` at all. The server pings the target's author and puts
  them into the reply's `mentions`.
- **The ping off**: `"allowed_mentions": {"parse": ["users", "roles", "everyone"],
  "replied_user": false}`. All three parse types stay allowed, so mentions typed into the text
  still ping; only the reply's own ping is off. The official client sets no other
  `allowed_mentions` field.
- A message that is no reply sends neither field.

**The pending row** is the official client's optimistic message: type 19 (`Reply`), its
reference (`kind` default, the target's ID, the channel, the guild in a guild channel) and, with
the ping on, the target's author as its only entry in `mentions`, so
`Store::reply_mentions_author` is true and the preview has its "@" before Discord answers.
With the ping off `mentions` is empty. The row has no copy of the target: queueing it makes the
target `Loaded` in the target store from the window's message, or leaves it as the hold kept
it (`ReplyTargetChanged` when that changes the answer, then `MessageInserted`), and the outbox
keeps the target past the bound for as long as the row is pending or failed.

*Akari:* a reply to the user's own message never pings: the core turns `mention` off, so the
body has `replied_user: false` and the row no mention of the user. The official client's bar
offers no ping there; the core doesn't rely on the host for it.

**The held target.** The official client sends a reply from the reference its pending-reply
store kept and needs no message for it. Akari's core checks a reply against the message, so
the host says when a reply starts: `Account::hold_reply(channel, message)` makes the target
`Loaded` from the window's message and keeps it for the channel, outside the window and past
the bound, patched by MESSAGE_UPDATE and made `Deleted` by MESSAGE_DELETE and
MESSAGE_DELETE_BULK like any target. One message is held per channel; another call replaces
it, and a call for a message that takes no reply answers false and leaves any existing hold
intact. The hold ends when a reply is queued in the channel (from then on the row names the
target), with `Account::release_reply(channel)`, when the channel leaves the store
(CHANNEL_DELETE, THREAD_DELETE, GUILD_DELETE, a READY without it) and with `Account::close`.
An evicted window doesn't end it. It lasts for the session and isn't written to the cache.

**Retry.** `retry_message` sends the same body again: the reference, the ping as it was queued
(kept beside the outbox, since a non-pinging row's `mentions` can't say it) and the nonce. The
official client does the same from its store of each optimistic message's send options.

**What may be answered.** `queue_message` refuses with `InvalidRequest`, before anything is
queued or sent, a target that is neither a loaded message of the channel the reply goes to nor
the one held for it, or whose `Store::message_actions` has no `reply` (the type, Send Messages
and Read Message History, a timeout, a pending, failed or ephemeral row). For a held target
that left the window the type and the flags are the preview's and the permissions the
channel's at that moment; a held target that was deleted is refused. An archived thread takes
a reply where a send would reopen it (not locked, or the user has Manage Threads), as the
official client offers Reply only where the user could unarchive. A thread's starter row takes
none: the official client gives the row no buttons and no menu, only Jump
([message-actions.md](../ui/message-actions.md#a-threads-starter-row)), and
`message_actions(thread, row)` answers nothing.

**Failure.** The official client tells no reply error apart: every refusal leaves the row
failed with its type and reference and shows its generic "Your message could not be
delivered." A target deleted before the send is the UI's to clear (the official client drops
the pending reply on the target's MESSAGE_DELETE, not on MESSAGE_DELETE_BULK); the server sees
a deleted target only inside that race.

- *Akari:* `RequestError::ReplyTargetDeleted` for Discord's refusal of the reference: HTTP 400,
  code 50035 with `errors.message_reference._errors[].code` `REPLIES_UNKNOWN_MESSAGE` (what the
  public API documents for a reference to a message that is gone while `fail_if_not_exists` is
  at its default), and, for a reply only, code 10008 Unknown Message. **Neither answer is
  observed.** The failed row stays with its text and its reference, and its target becomes
  `Deleted`, so its preview says so. Any other error on `message_reference` stays
  `RequestError::Discord`.
- A target deleted while the request is in flight: MESSAGE_DELETE makes the target `Deleted`
  and leaves the pending row alone. If Discord still creates the reply, the confirmed message
  replaces the row and keeps its reference to the deleted target (the answer may carry
  `referenced_message: null`, or no key; both leave `Deleted`). Whether the POST's answer
  carries `referenced_message` at all isn't known.
- Editing a reply that didn't ping must send the same `allowed_mentions` again, or the edit
  would add the ping (module 138399 `editMessage`); that is the edit's part.

`akari-cli send --reply <message_id> [--no-mention] <channel_id> <text>` sends a reply: it
loads the page around the target first, since the core answers only a message it holds.

## A thread's starter message

A thread started from a message begins with a `THREAD_STARTER_MESSAGE` (21): no content, only
`message_reference` (the parent channel's message) and `referenced_message`, which is the
message, `null` when it was deleted, or absent when "the backend did not attempt to fetch" it
([Messages](https://docs.discord.food/resources/message)). Get Message
(`GET /channels/{c}/messages/{m}`) "is not usable by user accounts", so when a page of the
thread brings a starter without its message, Akari asks the parent channel for the page of one
around it, `GET /channels/{parent}/messages?limit=1&around={id}`, through the rate limiter.

- The message whose ID was asked for is the starter. A page without it, or a Discord error (403
  Missing Access, 404) means it's gone: `StarterMessage::Unavailable`.
- A network or server error leaves it `Unavailable` too, and the thread's next page asks again.
- The message sent along, or its `null`, is kept beside the thread's window, not in the
  starter's record; a later page that leaves it out changes nothing. A starter that is itself
  a reply brings its target ([Replies](#replies)).
- Otherwise each thread's starter is asked for once per account. While the request runs the
  starter is `Loading`; once it settles, `MessageUpdated` for the thread's first message tells a
  list to read it again. The disk cache doesn't keep the starter's message, so a cached starter is
  fetched only when no fresh page of the thread brings the message along. A page that fails
  leaves a cached starter `Unavailable` without a request, and the next page asks.
- A live MESSAGE_CREATE of a starter without its message is fetched at once.
- An edit or a delete of the message heard while its fetch or a page of the thread runs is put
  over what that brings, as for a page's messages ([Loading history](#loading-history)).
- A loaded starter is the parent window's copy when that window holds the message, so a list
  reading it gets the newest edit; an edit in the parent sends no event for the thread's row.

## Sending

[Create Message](https://docs.discord.food/resources/message#create-message):
`POST /channels/{channel.id}/messages` with `{content, nonce, tts: false, flags: 0}`.

- **Nonce.** "Used for message deduplication (will be present in the returned object and
  accompanying Message Create Gateway event)." Like the official client, Akari sends a
  snowflake of the current time, as a decimal string, strictly increasing per account.
  "Sending multiple messages in the same channel with the same nonce in a short period of
  time will result in only the first message being sent"; how short is undocumented. A
  nonce isn't kept in history. `enforce_nonce` isn't in the reference and no user client
  sends it. The hidden `akari-cli send --repeat-nonce <channel_id> <text>` sends a message,
  then the same body again, to check that Discord ignores the repeat (**unverified** until
  then).
- **Pending.** `Account::send_message` adds the message at once to the window's outbox,
  with the nonce as its provisional ID and `Delivery::Pending` (`MessageInserted`). The
  outbox is shown after the window's messages and is never trimmed, and a window with
  messages in its outbox is never evicted. If the `send_message` future is dropped before
  Discord answers, e.g. because its task was cancelled, the message becomes failed.
- **Confirmed.** The REST response and the gateway's MESSAGE_CREATE both carry the nonce,
  and whichever comes first replaces the pending message: `MessageReplaced { pending_id,
  message }`. An echo counts only if its author is the current user: other users see our
  nonces too, and another client could send the same value. The message is then in the window if the window is at the present; otherwise
  it comes with the next load. The other one finds nothing pending: an echo is then handled
  like any repeated message, keeping only the user's own reactions of the row
  ([Reactions](dispatches.md#reactions)), and a response changes nothing, as the row its echo
  placed may have changed since (a reaction, an embed, an edit) or been deleted.
- **Failed.** On an error the message stays in the outbox as `Delivery::Failed`
  (`MessageUpdated`). `retry_message` sends it again with the same nonce; `discard_message`
  drops it (`MessageDeleted`).
- **Same nonce on every retry.** A 429 or 502/504 retry and `retry_message` all send the
  original nonce, so a request Discord processed before the client saw an error doesn't
  post the message twice, and the echo still matches.
- **Order.** Sends to one channel go out one at a time, in the order they were made,
  retries included (see [rate-limits.md](rate-limits.md)).
- **Where it goes.** Sending into a window that isn't at the present also jumps to the
  present, like the official client. The jump runs alongside the send and never holds it
  back; if it fails, the message is still sent. Sending into a stale window just queues;
  the refresh brings the confirmed message.
- **Content.** Empty or whitespace-only content is refused before any request
  (`RequestError::InvalidRequest`); Discord would answer 50006.
- **Length.** The limit is 2,000 characters without Nitro and with Nitro Basic, 4,000 with
  Nitro (`premium_type` 2) ([Discord's support article on Nitro](https://support.discord.com/hc/en-us/articles/115000435108)
  and its [Nitro Basic article](https://support.discord.com/hc/en-us/articles/33694251638295)).
  Nitro Classic (1) doesn't list longer messages among its perks, so it gets 2,000
  (**unverified**). Discord counts Unicode code points, not UTF-16 units or graphemes: a
  community test of an 80-character limit accepted 80 emoji and refused 81
  ([openclaw#156096](https://github.com/openclaw/openclaw/pull/156096); **unverified** by
  Akari until the manual check). Too long content is answered with HTTP 400, code 50035, and
  `errors.content._errors[0].code` `BASE_TYPE_MAX_LENGTH` with the message "Must be 2000 or
  fewer in length." ([a write-up of Discord's responses](https://github.com/mymoomin/RSStoWebhook/blob/3fabc7c5441f360d2f7d0b9331d3a2522e16b1cc/design/discord-api.md)).
  Discord's OpenAPI description gives `content` a maximum length of 4,000
  ([discord-api-spec](https://github.com/discord/discord-api-spec)).

- **Queueing and delivering.** `send_message` is `queue_message` followed by
  `deliver_message`. `queue_message` refuses empty or too long content and a closed account
  before anything is queued, and returns the pending ID; a UI that keeps a draft clears it only
  then. `deliver_message` sends a queued message (jumping a detached window to the present).
  A pending message is delivered by one call at a time: a second `deliver_message` or a
  `retry_message` for it while it's on its way fails with `InvalidRequest` and sends nothing.
- **Akari's check.** `message_length(content)` counts code points, and
  `Store::message_length_limit()` gives the limit for the current user's `premium_type`
  (2,000 before READY). `send_message` refuses longer content with
  `RequestError::TooLong { limit }` before anything is queued or sent. Discord's own refusal
  (50035 with `BASE_TYPE_MAX_LENGTH` on `content`) becomes the same `TooLong`, with the limit
  read from Discord's message, or Akari's limit when the message holds no number; the message
  then stays failed like any other. So a count that differs from Discord's never shows as a
  generic error.

## Slowmode

`Store::slowmode(channel)` says how a channel's slowmode applies to the current user:
`interval` (the channel's or thread's `rate_limit_per_user`), `exempt`, and `until`, when the
user may send again. It is `None` for channels without slowmode, for DMs and group DMs, and
for unknown channels.

- **Exempt:** the user's permissions in the channel contain `BYPASS_SLOWMODE` (bit 52); the
  owner and administrators hold every bit ([models.md](models.md)). An exempt user never has a
  cooldown.
- **A cooldown starts** when `send_message` or `retry_message` queues a message, as the
  official client starts it when the user sends, so a second send right after the first can
  be held back by the UI instead of failing at Discord. A message of the current user from
  another device (MESSAGE_CREATE whose nonce isn't the send that started the cooldown)
  starts it too, since Discord counts per user.
- **A failed send** clears the cooldown it started, unless something moved it since: Discord
  didn't count that message. A `RateLimited { retry_after }` answer (Discord's 20016, see
  [rate-limits.md](rate-limits.md)) instead holds the cooldown until at least `retry_after`
  from now.
- **The clock:** cooldowns are kept as monotonic instants and turned into wall-clock time
  when read, so changing the system clock doesn't stretch or cut them.
- No event reports a cooldown. It only changes with the user's own sends and messages, which
  already bring window events, so a UI re-reads `slowmode` for its channel on those.

## Errors

`RequestError` is what a load or send returns:

- `Unauthorized`: a 401. The token is gone: every later request fails at once, and the
  account closes with `GatewayError::AuthenticationFailed` like a gateway 4004, so a UI
  shows the login screen.
- `RateLimited { retry_after }`: still rate limited after the retries, or the wait would
  be longer than 10 s (see [rate-limits.md](rate-limits.md)).
- `CaptchaRequired(challenge)`: the request needs a captcha, which Akari doesn't solve
  yet. A send that needs one stays in the outbox as failed.
- `ServerError { status }`: a 5xx; trying again later may work.
- `Discord { status, code, message }`: an API error, e.g. 50013 Missing Permissions,
  50001 Missing Access, 50007 a user who doesn't accept the message (a 403), 10003 Unknown
  Channel, 50035 invalid form body
  ([JSON error codes](https://docs.discord.food/topics/errors#json-error-codes)).
- `TooLong { limit }`: the message is longer than the limit, Akari's or Discord's (above).
- `Network(TransportError)`, `UnexpectedResponse`, `InvalidRequest` (empty content, a
  failed message that isn't there, a message already being delivered), `Closed` (the account
  is closed).

None of them carries the token or message content.

## Editing and deleting

`Account::edit_message(channel, message, content)` and `Account::delete_message(channel,
message)` (`crates/akari-core/src/account/edits.rs`; the store's side in `state/edits.rs` and
`state/apply/edits.rs`). The references are
[Edit Message](https://docs.discord.food/resources/message#edit-message) and
[Delete Message](https://docs.discord.food/resources/message#delete-message).

**Everything here that shapes a request or reads an answer is from the code read of canary
671549, not observed** (modules 138399, 870801, 620632 and 753738): the bodies, the retries and
the error codes. No edit or delete of the official client was looked at in a network tab.
Answers are read leniently: an edit's 2xx whose body isn't a message still counts as taken.

### The requests

- **Edit:** `PATCH /channels/{channel}/messages/{message}` with `{"content":"…"}` alone. A
  reply sent without the ping keeps it off: when the message is a REPLY (19) whose target is
  loaded and whose `mentions` don't name the target's author (the official client's rule), the
  body is `{"content":"…","allowed_mentions":{"parse":["users","roles","everyone"],"replied_user":false}}`.
  No `flags`, `attachments`, `embeds` or nonce. The answer is the edited message.
- **Delete:** `DELETE /channels/{channel}/messages/{message}`, no body and no query; 204.
- **Which message:** the one the row shows, as `Store::shown_message` names it. A thread's starter
  row edits and deletes nothing: its `message_actions` are empty, as the official client gives
  the row no buttons and no menu
  ([message-actions.md](../ui/message-actions.md#a-threads-starter-row)).
- **An archived thread** is opened first (`PATCH /channels/{thread}` with
  `{"archived":false}`), as before a reaction.
- **Retries:** both may be repeated, so they follow the rule for such calls
  ([rate-limits.md](rate-limits.md)): a 429 waited out once, a 502, a 504 or a broken connection
  asked once more. *Akari:* the official client never retries a delete.
- **Lanes:** one route key per method and channel, so a channel's edits go out one after another
  (as in the official client's queue) and its deletes beside them.

### Before asking

- Without `MessageActions::edit` (`delete`), `InvalidRequest` and no request.
- Text the message shows already sends nothing and answers `Ok`, also without a connection (the
  official client compares too), unless a request whose answer was lost may have changed
  Discord's text: then it is asked for. Neither of the next two checks is made for it: a message
  longer than the user's limit now (written with Nitro) or one without text saves as it is.
  *Akari: the official client checks the length before it compares, and refuses an unchanged
  text past the limit with its alert.*
- An edit that changes the text and is longer than `Store::message_length_limit()` is
  `TooLong`, as a send, before the actions are looked at. Blank text on a
  message without attachments or stickers is `InvalidRequest`: the official client asks to
  delete the message instead. With attachments or stickers the text is sent as given, `""` or
  whitespace alike (the editor trims it first, so it sends `""`).
- Deleting a failed send discards it without a request, as the official client's local delete.

### An edit on its way

*Akari* (D162): the official client closes the editor at once and shows the old text until
MESSAGE_UPDATE comes; on every error but AutoMod it shows nothing and the typed text is lost.
Akari shows the saved text at once and keeps it when Discord refuses.

- **At once** every copy of the message takes the saved text: the row, a held message, a
  thread box's newest message, a forum card, a viewed thread's starter and a reply's line
  ([dispatches.md](dispatches.md#message-windows)). `Store::message_edit` is `Pending`, and
  the row's `MessageUpdated` says so.
- **One request at a time per message, the latest save wins.** A save while one runs replaces
  it; the earlier call answers `Ok`. When an answer comes, the newest save is asked for if
  Discord doesn't have it yet, also when it is the text on its way but was saved again after
  another device's edit came; a save back to the text Discord has before anything was asked
  ends the edit without a request.
- **The answer or the gateway, whichever comes first**, ends `Pending`: a MESSAGE_UPDATE whose
  text is the saved one, or Discord's 2xx. The answer is put on the copies when it is at least
  as new (by `edited_timestamp`) as what the gateway said: its text, edit time and mentions.
  Embeds and attachments are left to the gateway, which may have changed them since.
- **Meanwhile the copies keep the saved text**: a MESSAGE_UPDATE's text is noted as Discord's,
  so the echo of an earlier save or another device's edit never flickers through. At the end
  the copies show the newer of the answer and the gateway's text, so another device's later
  edit wins. The newest edit Discord took of a message is kept while the user's edit of it
  lasts, a refused one too, and for the last 16 messages whose edit ended, however it ended
  (taken, settled without a request, a refused text saved back, a refusal dismissed or let go):
  an update older than it leaves the text, edit time and mentions alone, and a copy read before
  it (a page, a thread's starter, a fetch, the disk) gets it. A save settled by a 2xx that isn't
  a message, with no echo or page before it, has no edit to keep.
- **A failure after the gateway showed the saved text** counts as done: Discord has it, the
  answer was lost. Not a 10008: the message is gone, whatever the echo showed.
- **A refusal** puts Discord's text back on every copy, and `Store::message_edit` is
  `Failed { content, error }` with the text the user saved, until the message is saved again,
  `Account::dismiss_edit` or its deletion. A new session keeps it; past 16 refused edits the
  oldest other one goes, and its row is told (`MessageUpdated`). A save after a refusal is
  asked for unless Discord has that text by what it last said (the gateway may have brought
  another device's edit since). After a request whose answer was lost, which may have reached
  Discord, the next save is always asked for, also once its refusal was dismissed or let go; that
  doubt is kept for the last 64 such messages.
- **A page** that loads while the saved text still shows has it too, in its rows and in the
  replies' lines it brings: the page may have been read before Discord took the save. Its text,
  when its edit is newer than what was heard, is noted as Discord's, for a refusal to put back.
  So it is with every other answer that brings a copy of the message: a starter's fetch, a
  thread list sync, post-data, a thread search, a page of older threads or posts and the answer
  to a post's creation.
- **The disk cache** writes a message with an unconfirmed save with Discord's text, in its row
  and in the reply lines that show it.

| Answer | Official client | `EditError` |
|---|---|---|
| 400, code 200000, 200001 or 200002 (AutoMod) | the old text with "(reverted)" and a notice with Discord's message | `MessageBlocked { reason }`, Discord's message |
| 429, code 20022 | alert "You are being rate limited." / "To keep announcements speedy, published messages can only be edited 3 times per hour. Please try again in {minutes} minute(s)." | `TooManyEdits { retry_after }`, at once |
| 403 (50005 someone else's, 50001, 50013, any other) | nothing shown | `Forbidden` |
| 10008 | nothing shown | `Deleted`; the message leaves every copy, as for a delete's 10008 |
| 429 | waits `Retry-After` and asks again | `RateLimited { retry_after }` after the one retry; at once without a wait to go by |
| 400, 50035 with `BASE_TYPE_MAX_LENGTH` on `content` | (refused before asking) | `Request(TooLong { limit })` |
| anything else | nothing shown | `Request(RequestError)` |

20022 holds back no other request: Discord's alert speaks of published messages being edited
three times an hour, so the limit is taken to be per message, and neither the route key nor its
bucket is held for the hour, whatever the answer's rate limit headers say (not observed).

### A delete on its way

- `Store::deleting` is true at once: the row dims (`MessageUpdated`), and its actions offer
  neither Edit nor Delete meanwhile.
- **204, or 10008** (gone already): the message leaves every copy at once, as for the gateway's
  MESSAGE_DELETE: the row (`MessageDeleted`), a thread box's newest message, a forum card,
  a reply's line (`Deleted`) and a viewed thread's starter (`Unavailable`). Its edit is
  forgotten. The thread box's count waits for the gateway's MESSAGE_DELETE, which comes with
  the answer or before it, so the delete is counted once; the rest of that echo finds nothing.
  A 10008 for a message deleted while Akari was offline comes with no MESSAGE_DELETE: the count
  stays until the thread's next refresh.
- **Any other answer** clears `deleting` (`MessageUpdated`) and is returned as a
  `RequestError`. *Akari:* the official client shows nothing and the row stays.
- A delete whose future is dropped before the answer (a cancelled task) leaves the row as it was,
  undimmed, unless the gateway's MESSAGE_DELETE took it already.

### Up arrow

`Store::newest_editable_message(channel)` is the message Up arrow in an empty composer edits:
the newest loaded one (pending and failed sends aren't loaded messages) whose
`MessageActions::edit` is true, wherever the window is, as the official client's
`getLastEditableMessage`. A thread's starter row is never the pick: the rule asked is the row's
own, which a system message never passes, not the actions of the message it shows.

### akari-cli

`akari-cli edit <channel> <message> <text…>` and `akari-cli delete <channel> <message>` load the
message, then edit or delete it.

## Pins

`Account::load_pins(channel)`, `load_more_pins(channel)`, `pin(channel, message)`,
`unpin(channel, message)` and `ack_pins(channel)` (`crates/akari-core/src/account/pins.rs`); the
list is `Store::pins(channel)` (`state/windows/pins.rs`, `state/apply/pins.rs`). The plan's
D167 has the newer routes only, the only ones in the official client's bundle.

**Everything here that shapes a request or reads an answer is from the code read of canary
671549, not observed** (modules 687709 and 218461): the paths, the page size and cursor, the
answer's shape, the error codes and the ack's tries. No pin, unpin or pins list of the official
client was looked at in a network tab. Answers are read leniently.

### The requests

- **The list:** `GET /channels/{channel}/messages/pins?limit=25`, and for a later page
  `&before=` the last pin's time as JavaScript's `toISOString()` writes it (UTC, milliseconds,
  `Z`; percent-encoded: `2026-10-02T09%3A30%3A00.250Z`). The answer is `{"items": [{"pinned_at":
  "…", "message": {…}}], "has_more": …}`, the newest pin first. A pin whose message doesn't read
  is left out, a missing or broken `pinned_at` takes the message's own time to show (the next
  page goes on from the page's last pin time Discord gave), a missing or broken `has_more` is
  false; an answer that isn't such an object, or has no `items`, is `UnexpectedResponse`.
- **Pin:** `PUT /channels/{channel}/messages/pins/{message}`; **unpin:** `DELETE` on the same
  path. No body, no query; the answer isn't read.
- **Ack:** `POST /channels/{channel}/pins/ack`, the read state's old path, no body.
- **Which message:** the row's own, or one only the pins list has. A thread's starter row offers
  neither Pin nor Unpin, as in the official client, whatever its original allows
  ([message-actions.md](../ui/message-actions.md#a-threads-starter-row)).
- **An archived thread** is opened first (`PATCH /channels/{thread}` with `{"archived":false}`),
  as before an edit.
- **Retries:** the list, a pin and an unpin may be repeated, so they follow the rule for such
  calls ([rate-limits.md](rate-limits.md)): a 429 waited out once, a 502, a 504 or a connection
  that broke asked once more. *Akari:* the official client's list has its HTTP layer's two
  retries, its pin and unpin none. The ack goes through the store's own tries
  ([below](#the-ack)).

### Before asking

- Without `MessageActions::pin` (`unpin`): `PinError::Request(InvalidRequest)`, no request. A
  message a page or the gateway of this connection put in the pins list counts as pinned there,
  whatever an older copy of it says, and one a complete list lacks as unpinned. After a new
  session the list still shows the earlier connection's pins until its first page lands, but
  they don't decide: until then the message's copy does, so a copy that says `pinned: false`
  offers Pin, and an unpin asked for it is refused with `InvalidRequest`.
- A pin or an unpin changes nothing in the store (D162): the gateway's MESSAGE_UPDATE flips
  the message's `pinned` and its place in the list, and CHANNEL_PINS_UPDATE the dot.

| Answer | Official client's alert | `PinError` |
|---|---|---|
| 30003 | "The Pin Broke": "…You may have hit the limit of 250 pins in channel #name." (in a DM: "in this channel.") | `TooMany { limit: 250 }` |
| 50083 | "Invalid Thread Archive State" | `Archived` |
| 50021 | "Invalid Message Type" | `SystemMessage` |
| 50019 | "Invalid Channel Type" | `WrongChannel` |
| 50001; 50013 or another 403 | "No Access"; "The Pin Broke" with Discord's message | `Forbidden` (*Akari:* one for all) |
| 10008 | "Unknown Message" | `Gone`, the message leaves every copy, as for a delete's 10008; for an unpin, done (*Akari*: the pin went with the message) |
| anything else | "The Pin Broke" with Discord's message, without a code "Error" | `Request(RequestError)` |

The official client's unpin has one alert for every failure ("The Pin Is Stuck!" with Try
Again); `PinError` tells them apart all the same. 250 is the number the client prints for every
kind of channel (`PIN_LIMIT`).

### The pins list

- **Its own store**, per channel, beside the windows (D167): `PinsPage { items, has_more,
  state }`, each item a `PinnedMessage { message, pinned_at }`, the newest pin first.
  `PinsState` is `NotLoaded`, `Loading`, `Loaded` or `Failed`; `Failed` without items is a
  page that failed with nothing to show (the first, or a later one after the pins shown went),
  never an empty list. *Akari:* the official client shows its empty
  state for both. `PinsChanged { channel_id }` says to read it again. A loaded list reads
  `NotLoaded` while the channel's `last_pin_timestamp` is newer than any pin time it placed,
  with `PinsChanged` whenever a write makes it so (CHANNEL_PINS_UPDATE, a channel update,
  PASSIVE_UPDATE_V2, or a thread object in a request's answer: a history page, a pins page, a
  thread's starter): an open list asks again without the dot's event, which a muted channel
  never sends.
- **`load_pins`** asks for the first page when the list is `NotLoaded`; after a failed page where
  Discord had no more (a first page or a reload failed) or no pin of this connection is left to go
  on from; or when the channel's `last_pin_timestamp` is newer than any pin time the list placed
  (a pin whose MESSAGE_UPDATE never came; an empty list has seen the time the channel had when
  it was asked). Otherwise nothing: a page on its way, a list that is current, or one with more
  whose page failed (`load_more_pins` asks again). The official client asks again only after a
  failure or a new connection. **`load_more_pins`** asks for the page after the last pin of this
  connection while `has_more`, also after a failed one. With no such pin to go on from (no page
  of this connection landed yet, or all its pins went: a bulk delete, unpins elsewhere) it asks
  for the first page, which reconciles from the start. Paging goes on only while Discord has more
  and the page's last pin time Discord gave is older than the one it was asked before; any other
  page would be asked again from the same pin, so paging stops there. Only Discord's
  `has_more: false` ends the list: until then a message the list lacks may be on a page not
  loaded.
- **A page takes the place of the pins whose times it covers**: from its last pin's time up to
  `before` (the first page: up to now), everything older when Discord has no more. A pin listed
  twice is listed once, as the page has it; a message of another channel is left out; every
  message of a page is pinned. A pinned reply's `referenced_message` feeds the reply targets,
  and a pinned message a reply names answers it. The host's message preparer runs on the page
  before the store has it, as on a history page.
- **Kept current on every copy of the message** ([dispatches.md](dispatches.md#message-windows)):
  MESSAGE_UPDATE patches a listed message and `pinned: false` takes it out; deletes and bulk
  deletes take it out; reactions count on it; the user's own edits and deletes reach it as every
  copy, and a page loaded while an edit waits shows the saved text, in its pins and the reply
  lines. `Store::reactions` and `Store::message_actions` answer for a message only the list has.
- **A new pin** (`pinned: true` for a message the list lacks) goes to the front when a copy the
  store holds (a window's, a held message, a viewed thread's starter) said it wasn't pinned, or
  when the list is complete (every page of this connection loaded, the last with `has_more:
  false`); else it waits for its page, being an older pin edited on a page not loaded yet, or a
  message the store has no copy of.
  *Akari:* the official client puts every pinned update it lacks at the front, an edit of an old
  pin too. Its time is this device's clock, never before the newest pin, until the channel's
  newest pin time names it: CHANNEL_PINS_UPDATE before or after the update, a newer time naming
  the oldest such pin first, as the pins came; the pins that came after it never show an
  earlier time than the one it was named. Every pin time Discord names waits for a pin the
  gateway places to take it; one still waiting may be a pin the list lacks, so the list stays
  behind (`NotLoaded`), also once a later pin is named, until a first page asked after the time
  was named lands: one named while a first page loads keeps the list behind after that page.
- **Changes while a page loads** are put over it, like a history page's: an update unless the
  page has a newer edit, a delete, an unpin, a reaction (for a message a reaction reached
  meanwhile, a copy of this session gives its counts, else the reaction is applied once: a
  window's copy as for a history page ([dispatches.md](dispatches.md#reactions)), or the list's
  own pin where a page of this connection listed it or the gateway placed it from a copy of this
  session; every other message keeps the page's counts, newer than a history row a new session
  left unreconciled). A pin placed by the gateway meanwhile stays when the page lacks it: the
  page predates it. An unpin and a repin meanwhile keep the gateway's copy and its new pin time
  where the gateway placed one, also over the page's copy; without one, the page's copy stays.
- **A new session** leaves every list shown and `NotLoaded`; a page asked before it is dropped,
  and the reload reconciles page by page, the pins further down shown until a page reaches them.
  *Akari:* the official client empties its pins cache on a new connection.
- **Bounded:** the lists of the 10 channels whose pins were asked for last (`PinsChanged` for one
  that goes); a deleted channel or a left guild takes its list. Not in the disk cache.
- **Signed attachment links** are renewed by the image tier whenever one is asked for, so the list
  isn't reloaded for links that expire within the hour, as the official client's popout does.

### The ack

`ack_pins` acks only while `Store::pins_unread` is true (the official popout's rule: on opening
and on a new pin while it is open), up to the channel's newest pin. The store has it at once
(`PinsUnreadChanged`) and keeps it if the request fails, as the official client does. Three tries,
2 s and then 4 s apart or a longer `retry_after`, for network failures, 5xx answers and rate
limits; Discord's refusal ends them, and a 401 closes the account. *Akari:* the official client
tries again after any failure and waits for the network first. One ack runs per channel at a time:
one asked while a try is under way goes again after it, with three tries of its own; none goes
after the account closes. Not replayed over a READY prepared meanwhile, unlike a message's ack.

### akari-cli

`akari-cli pins <channel>` lists every page while the list has more (it stops early only where
paging can't go on: a page that doesn't move back from where it was asked), each pin as `pinned
<time UTC>` before the message's line; `akari-cli pin <channel> <message>` and `unpin` load the message, then pin or unpin it.

## Live messages

MESSAGE_CREATE, MESSAGE_UPDATE and MESSAGE_DELETE change only windows; see
[dispatches.md](dispatches.md). In large guilds Discord sends them only to sessions that
subscribed to the guild, so `Account` subscribes every guild with a viewed channel. In
large guilds it also subscribes the viewed channels' member lists, like the official
client; that isn't needed for live messages, even in a guild of millions (verified on
2026-10-09, [gateway.md](gateway.md#guild-subscriptions)).

*Akari:* a MESSAGE_UPDATE older than the edit shown (an earlier `edited_timestamp`, or none for
an edited message) is skipped in windows, reply targets, forum previews and thread boxes; the
official client merges every update (module 432005). An update is a full message, so an edited
message's update carries its edit time.

Observed on 2026-10-09 with `akari-cli tail` on a test account:

| Server | op 37 | Live |
|---|---|---|
| Small (under 250 members) | guild flags | new, edit and delete |
| A few thousand members | flags and `channels: {<channel>: [[0, 99]]}` | new and edit |
| Millions of members, default | flags and the channel range | new messages; the guild's edits and deletes arrived too |
| Millions of members, `tail --flags-only` | flags only | new messages |

A first run in the server of millions showed nothing live because the account was only
previewing it: a previewed guild isn't in READY, so no op 37 was sent. Previewing guilds
is an open point for a later milestone.

## Components V2

A message with the `IS_COMPONENTS_V2` flag (`1 << 15`,
[message flags](https://docs.discord.food/resources/message#message-flags)) is laid out
entirely by its `components`: text displays, sections, containers, media galleries and so on.
Its `content` and `embeds` don't work, polls and stickers are disabled, and attachments show
only where a component exposes them
([components](https://docs.discord.food/resources/components)). Without its components it
would show as an empty row.

Akari doesn't model `components` yet. The state message keeps the flag, the FFI record says
`components_v2`, and the apps show a one-line placeholder instead of the layout; the row still
lists the message's attachments. Reading and rendering the components is a later milestone.

## Emoji and stickers in a message

What a custom emoji's or a sticker's popout shows comes partly from the store, partly from
Discord (canary 649848's calls):

- The user's servers carry their custom emoji in READY and GUILD_CREATE (`emojis`) and
  GUILD_EMOJIS_UPDATE (the whole list); akari-core decodes them with their names and
  availability ([models.md](models.md)) and keeps each server's emoji (name, animated,
  available, managed, roles), sorted by ID (`Guild::emojis`, `Store::emoji_guild`), in memory
  and in the disk cache's guild row. The emoji picker reads them too
  ([emoji-picker.md](emoji-picker.md)).
- `GET /emojis/{emoji.id}/source` (`Account::emoji_source`): `{type: "GUILD" | "APPLICATION",
  guild, application}`. A guild is answered only while it's discoverable; its object has `id`,
  `name`, `icon`, `features` (DISCOVERABLE, VERIFIED, PARTNERED), `emojis` and
  `approximate_presence_count`. The official client gives it 5 s and shows the invite-only line
  on any failure.
- `GET /stickers/{sticker.id}` (`Account::sticker`): `type` 1 (a Discord pack, `pack_id`) or 2
  (a server's, `guild_id`), `format_type`.
- `GET /stickers/{sticker.id}/guild` (`Account::sticker_guild`): the discoverable server, with up
  to 30 `stickers`.
- `GET /sticker-packs/{pack.id}` (`Account::sticker_pack`): `name`, `stickers`.
- Nitro (`premium_type`): any tier counts for emoji; for stickers only Nitro (2) and Basic (3),
  not Classic (1).

## Attachments and Discord's content scan

What akari-core keeps of an attachment, and the requests behind its covers
([attachments.md](../ui/attachments.md)):

- `title` (the name without its extension when Discord changed the file's name),
  `placeholder` (a thumbhash, kept only with `placeholder_version` 1), `flags` (2 a media post's
  thumbnail, 8 a spoiler, 16 explicit, 32 animated, 64 gore, 128 self-harm) and
  `content_scan_version` (missing until Discord scanned it, 0 when it can't).
- An attachment with the thumbnail flag is a media post's chosen tile (from the client's code,
  module 256265; not observed): the official client shows it alone on the post's card in a
  media channel and leaves it out of the message's own attachments. `Store::shown_attachments`
  leaves it out too, and `Store::shown_thumbnail(message)` gives the first such attachment
  that is an image or video with a size, with its cover by the rule for other media. Its image
  is asked by its attachment key like any other.
- READY's `explicit_content_scan_version` is the newest scan. Media counts as unscanned without
  a version, or, where gore is covered, with one below the smaller of READY's and 4 (the
  official client's `validContentScanVersion`).
- `PATCH /channels/{channel.id}/explicit-media {message_ids: [1–75]}` asks Discord to scan; the
  answer is a 204 and the results come as MESSAGE_UPDATEs with the versions and flags. akari-core
  asks for every message whose media waits (loaded, created or updated, not the user's own, only
  where a setting covers something) in a viewed channel, a viewed thread's starter message among
  them, or in a pins list, also of a channel not viewed, as the official client does (*Akari:*
  the recent mentions' too); once per message per session, per channel in chunks of 75, after up
  to 0.8 s; 3 s after asking it stops
  waiting, answered or not and however long the request takes (the client's −1). *The official
  client sends a channel's messages in one request; the docs' limit is 75.* *An ask that failed
  with a network or server error or a rate limit goes again with the next READY or page while the
  media is still unscanned; a READY forgets the asks of messages no window, starter, pins list or
  the recent mentions show.*
- A DM's covers depend on whether the author is a friend: RELATIONSHIP_ADD, _UPDATE and _REMOVE
  update that author's messages with media.
- The user's `nsfw_allowed` (READY's user, USER_UPDATE) is `false` for a user Discord knows is
  under 18 and missing while it doesn't know. A guild's `owner_configured_content_level` 1
  (explicit) or 3 (age-restricted) gates every channel; channels and their threads carry `nsfw`.
