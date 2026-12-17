# AkariKit

Shared Swift package with the logic and view models used by both the macOS and iOS
apps, built on the Swift bindings from `akari-ffi`.

## Building and testing

The package needs akari-ffi's XCFramework and generated Swift bindings, which aren't checked
in. Build them first (needs full Xcode), then test:

```sh
apps/apple/build-ffi.sh             # release, Apple silicon and Intel
apps/apple/build-ffi.sh --host-only # just this Mac's architecture, for local iteration
swift test --package-path apps/apple/AkariKit
```

Run the script again whenever akari-ffi changes. Both outputs are build products: the
generated Swift and the library must come from the same akari-ffi build, because UniFFI
compares checksums when the library loads, so committing either would only let them drift.

## Targets

- `akari_ffiFFI`: the XCFramework (static library, C header and module map).
- `AkariFFI`: the generated `akari_ffi.swift` plus hand-written value types: typed IDs
  (`Snowflake<Marker>` with `UserId`, `GuildId`, `ChannelId`, …), the `Permissions` bits, and
  akari-core's error texts as `LocalizedError`. The generated code stays in its own target
  because it doesn't compile with MainActor as the default isolation.
- `AkariKit`: re-exports `AkariFFI` and adds the platform glue (`KeychainTokenStore`,
  `HostInfo.current`, `AccountMemory`), the view models and the image tier (below). Its
  `Resources/animated.webp` is the launch probe's input.

How state crosses the boundary is described in `crates/akari-ffi/README.md`.

## View models

All of them are `@MainActor @Observable` classes. They hold Swift copies of what is on
screen, so views render from them without calling into Rust.

- `AppModel` restores the last account or shows the login screen. `AccountMemory` keeps only
  the user ID; the token stays in the Keychain, and the open session's `Token` object stays in
  memory. After a login it saves the token and opens the session. A session that ends with
  `AuthenticationFailed` returns to the login screen and deletes the token and the account's
  cache with `forgetAccount`, without sending the token to Discord again. Any other close
  keeps the session on screen; `reconnect()` opens a new one from the token in memory, with
  the same drafts; the old account's pending and failed messages become drafts of their
  channels.
  `suspend()` and `resume()` disconnect and reconnect the open session around sleep.
  A restored launch and a wake call `client.warmUp()` first, so the first message load finds
  an open REST connection; a restored launch also calls `client.preload(userId:)`, so the disk
  cache is read while the token is. A launch without an account calls `clearCaches()` in the
  background. `prepareToQuit(limit:)` writes the open session's cache and returns within the
  limit (1 s by default) either way.
  `logOut()` runs once: it deletes the token and the cache with `forgetAccount` first, and if
  that fails it stays on the session and sets `logoutError`; otherwise it shows the login
  screen and ends the session on Discord in the background (`endSession(token:)`), setting
  `warning = .logoutNotConfirmed` if Discord doesn't confirm. A new login can't lose its token
  to a late logout, since the Keychain item is gone before the login screen shows.
  Notifications go to the `NotificationPresenter` and the app badge to the `DockTile` it is
  given (`SilentPresenter` and none by default, so nothing shows in tests); each session gets
  both. `start()` first removes the last launch's notifications, as the official client does; a
  log out, an expired session or `reconnect()` takes back what the session posted and clears the
  Dock's badge, since the next session's core has no records of them. `bringForward` and
  `windowFocus` are the host's: one raises the main window, the other says whether Akari is
  active and the window holds the key, which a starting or reconnecting session tells the core
  before it connects. `openNotification(_:)` is a notification's click: it calls
  `bringForward` and opens the route's channel where it lives in the open account's session
  (`SessionModel.openNotified(_:)`; a voice or stage chat opens its server), keeps a click that
  comes while the last account is being restored until its session starts (a login screen drops
  it), and opens nothing for another account. A click whose channel the store doesn't have
  before READY, as at a launch before the cache is read, waits and the last place isn't loaded
  meanwhile: the restored cache opens the channel when it has it, else READY does, fetching a
  thread or post first. Going anywhere before then drops the click.
- `NotificationsModel` (`session.notifications`) shows the core's notifications on the
  presenter (`docs/ui/notifications.md`). For each channel a batch names
  (`notificationChannels`) it reads `notificationIds(channelId:)`, takes back what it posted
  that the core no longer keeps (the twenty newer, a channel opened, read or focused again) and
  posts what is new, oldest first, each post waiting for the one before (their avatars are
  asked for at once, none for one taken back meanwhile): the message ID as
  identifier, the channel as thread, the core's title, `NotificationText`'s body (`nil` posts
  nothing), the default sound unless the sounds preference is off, the route in `userInfo` and
  the author's avatar as a circular 128-pixel PNG in a file of its own (`NotificationAvatar`),
  waited for 5 s at most. One taken back while its avatar loads or while it posts never shows
  or is removed again. With desktop notifications off it posts nothing, and those never show
  later. `askPermissionOnce()`, the first time the session is online, asks only while the user
  hasn't decided, and what comes while it asks waits for the answer; `authorization` is read again before each post, and denied posts nothing,
  with one log line (`app.akari`, `notifications`). `end()` takes back what the session posted,
  and the model posts nothing after it, also from the rest of the batch that ended the session.
- `AppBadgeModel` (`session.appBadge`) puts `Store.appBadge()` on the `DockTile`:
  `label(_:unreadBadge:)` is the number, else "•" while a server shows unread and the unread
  badge preference is on, else `nil`. It reads the badge at the start, after READY or the
  restored cache and on `appBadgeChanged`, sets the tile only when the label changes, and
  `end()` clears it for good. Without a tile nothing is read.
- `LoginModel` runs the QR code login beside the email/password form (MFA, SMS, new
  location); whichever finishes first logs in and cancels the other. A captcha shows as not
  supported yet.
- `SessionModel` holds the connection, the current user, the open place (home or a guild) and
  the channel last opened in each guild and at home. The disk cache's state (`restored`, or a
  store already restored when the session starts) shows before READY: everything is read as
  after READY and the last place and channel reopen once. The first READY then checks that
  place and falls back as it would at a READY restore (a gone guild to home, a hidden channel
  to the guild's first one, a gone conversation to nothing). It owns `ServerListModel` (the
  server list in the user's order: `items` are servers and folders, `guilds` the same servers
  with folders opened; a folder's expansion is Akari's own, kept per account in
  `AccountMemory`, and starts collapsed; `badges` holds each server's `Badge`, and
  `tileBadge(of:)` adds up a collapsed folder's, while an expanded one shows nothing),
  `DirectMessageListModel` (the DM list, the latest conversation first, with each one's
  recipients, name and `Badge`; `unread` holds the conversations with mentions, newest first,
  for the rail's icons under Home), `ChannelListModel` (the open guild's channels with their
  listed threads after each parent, their badges, which of them their own settings mute, and
  `shown(open:)`, which shows them as the official client does: the thread open full width
  (`setOpen(_:)`, called by the session) keeps a row at the top of its parent's threads while
  it isn't listed; a muted channel that isn't open shows only its unread and mentioned threads;
  with "hide muted channels" muted channels and threads are left out, except the open one and
  a channel with threads that show; and `staysWhenCollapsed(_:open:)`) and
  `MessageListModel` (the open channel's messages and loads; `failedLoads` keeps each kind of
  load's last failure; `lastLoad` is the last load's `LoadTrace` with akari-core's
  `LoadReport` and the model's read time, and `openedAt`/`openedFrom` say when the channel
  opened and where its first rows came from, for the `load` log; `revealedSpoilers` holds the
  spoilers revealed with `reveal(_:)` for as long as the model lives, so switching channels
  hides them again, as Discord does; rows are read again after the events that rename the
  users, roles or channels its mentions show). `go(to:)` opens a channel where it lives, in
  its guild or at home, for links and mentions that name another server's channel.
  `AccountMemory` keeps the last place and channel per account, and the session's
  first READY reopens them, as Discord does after a restart. `notice` is what a connection bar
  says (`ConnectionNotice`: connecting, reconnecting, offline after `suspend()`, or closed with
  its error), with the delay before a bar shows it. `focused` is the main window key with the
  app active (`setWindowKey`, `setAppActive`): the core hears it (`Account.setWindowFocused`)
  once before connecting, so Identify carries it, and on every change after, never the same
  value twice.
- `ComposerModel` (`messages.composer`) holds the channel's draft, kept per channel for the
  session, its length as Discord counts it and the limit, whether the user may send there
  (`locked` for a locked thread, where only moderators can),
  the slowmode from akari-core, and the problem shown under the composer in Akari's words.
  `submit()` sends the trimmed draft unless it is blank, too long or held back by slowmode,
  and clears it only once the core has queued the message;
  `retry(_:)` and `discard(_:)` act on failed messages. `reply` is the channel's pending reply
  (`PendingReply`: the message, its author's name, `mention` and whether the bar shows the
  switch), one per channel, kept with the draft while other channels are open:
  `startReply(to:shift:)` starts it where `MessageActions.reply` allows (the ping on by
  `replyPings`, off with Shift) and asks for the focus (`focusRequests`),
  `toggleReplyMention()` is the bar's switch, `cancelReply()` its ✕. It ends when the send is
  queued, when its message is deleted (a bulk delete too, or `ReplyTargetChanged` to deleted),
  when its channel or server is removed (not for an outage), and when the core refuses the
  reply before queueing it (`Problem.replyTargetGone`; the draft stays). `startReply` holds the
  message first (`Account.holdReply`), so the reply can be sent after the message left the
  loaded ones, and starts nothing when the core refuses the hold, leaving the pending reply and
  its hold as they were; `reply`'s setter lets go on an end other than the send
  (`releaseReply`; the core does that itself when it queues the reply or the channel goes). A
  reply read back from the session's drafts on returning to a channel holds nothing again: the
  core's hold lasts for the session. A server outage or a reconnect ends the hold but not the
  reply: Reply on its message holds it again, else its send can end in
  `Problem.replyTargetGone`. The bar's name is the list's: the message list renames it when
  names change, from the row or, once the message left the list, from the held preview.
  `replyWasRefused(_:)` says whether a failed message is a reply Discord refused for its
  deleted message (`RequestError.ReplyTargetDeleted` on its send or retry, until the next retry
  or its discard); the row has it as `replyRefused`.
- `EditModel` (`messages.editor`) is the channel's edit of one of the user's messages in its
  row (`docs/ui/edit-delete.md`): `editing` (the row's message, a refusal's `EditProblem` and
  `opening`, which counts the times the editor takes `text` and the focus), `text` as the
  editor writes it, `remaining` from a tenth of the limit (`messageLengthLimit`, 4,000 with
  Nitro). One per channel, kept with its text in the session's drafts while other channels are
  open. `start(_:)` opens it where `MessageActions.edit` allows (Edit, Edit Message, and Up
  arrow through `messages.editNewest()`, the core's `newestEditableMessage`), `cancel()` is
  Escape and "cancel", `save()` Return and "save": unchanged text sends nothing, emptied text on
  a message without attachments or stickers asks to delete it (the session's
  `deleteQuestion`), text past the limit stays with `.tooLong`, anything else closes the editor
  and goes to `Account.editMessage`. A refusal opens the editor again, in the message's own row
  (never a thread's starter row), with the saved text and `.refused(error)`, from the message's
  `edit` (`.failed`) or the thrown error, whichever comes first, then `dismissEdit`; one waits
  while another edit is open and opens when that ends or the channel opens again, also one
  refused before asking, which the core keeps no record of (the session's drafts keep it).
  `.Deleted` opens nothing. The edit ends when its message is deleted (bulk deletes too), in a
  channel that isn't open too (the session's batch), or when the list's loaded rows would show
  it and don't (a delete nothing told of, seen as the channel opens or loads). An end the user
  made gives the composer the focus (`focusRequests`); any other only while the host's editor
  has it (`editorFocused`). `MessageListModel.escape()` and
  `SessionModel.escape(from:)` end an edit before a pending reply, per pane.
- `ViewerModel` is the media viewer's (`docs/ui/viewer.md`): `attachments(of:from:shows:)` and
  `embed(_:from:)` pick the items a click opens (a message's shown images and videos, an embed's
  gallery, its image or GIFV alone), and `messages.viewer(_:at:of:)` makes the model with the
  row's author and time and whether the channel hides download options. `next()`,
  `previous()` and `select(_:)` move (wrapping), `preloads` names the neighbours to ask for early,
  `actions` and `details(of:)` say what the buttons and View Details offer, and
  `originalURL(of:)` and `save(_:to:)` reach the original.
- `CollapsedCategories` (`session.collapsed`) keeps the collapsed categories per guild across
  launches; `visible(_:in:keeps:)` leaves out a collapsed category's channels except those the
  channel list keeps: the open channel, channels with mentions, and unread channels unless the
  category is muted (then only mentions stay, as in Discord); unread and mentioned threads
  stay, muted category or not, with their channel. Discord's clients don't sync
  collapse, so it stays Akari's own (per guild, shared by the accounts on this Mac), and Akari
  never collapses a category on its own.

The session replaces `messages` on its own when the open channel is deleted or the user can
no longer see it, and a new `MessageListModel` loads nothing until the view calls `open()`.
An open thread that stops being listed (left, closed, or read past its window) stays open,
as in the official client; only its deletion closes it. `openParent()` opens the open
thread's channel, for the thread header's link. `openBeside(thread:from:)` opens the thread a
box or a "started a thread" line in the open channel names beside it, in the split view (`split`,
with the thread's record in `splitChannel` for its header and menu), fetched first when the
store doesn't have it; nothing opens when Discord refuses it, it's gone or the fetch fails, nor
once the user opened something else or clicked another thread meanwhile. Each channel keeps its
split thread: opening another channel hides it, coming back reopens it from the store's window,
and `AccountMemory` keeps the threads per account, with each channel's server, across launches.
After READY a remembered thread READY didn't list as joined is checked once per session with
`Account.checkThread` (the cache keeps unjoined threads, deleted ones too); refused or gone
drops it, a failed request keeps it for the next launch, and an answer for a server the store
lacks is asked again. One request per thread runs at a time, which a box click shares. A
server the user leaves (not one down for an outage) takes its splits, at once or at the next
READY. `closeSplit()` (the X), a thread's row and the open channel's own row (`open(channel:)`)
forget it; `openInFullView()` only opens the thread full width, and the channel keeps its
split, as in the official client; `openInSplitView()` opens a full-width thread's channel with
the thread beside it; the thread's deletion closes it, and so does losing it: a private thread
the user is no longer a member of (without Manage Threads), or a thread whose channel they can
no longer see, which Discord announces with no THREAD_DELETE. `focusSplit` and `focusChannel` ask
the view to move the focus to the split's or the channel's composer (`splitFocused()`,
`channelFocused()`). The sidebar keeps the channel selected: the split thread never gets a kept
row. `reading` holds both lists while each is fresh at its bottom; scrolling one clearly away
stops only that one until the next click or key press, and so does a split the session shows on
its own (after a request or a batch, not with its channel or the user's click). `escape()` marks
both read, ends both lines and loads each present, or, with nothing to load or mark read in
either (as the official client's key handler, also with a list scrolled up), ends both lines,
closes the split and returns false. A row's `threadLinked` is false for such a line once the thread is unavailable. A
row's `threadBox` (`ThreadBox`) is the box of the thread started from its message, or that its
"started a thread" line is about: the name, the count as Discord words it, the second line
(`Bottom`: the newest message with its author, no recent messages, no messages yet) and the time
it's measured from; `ThreadBox.relativeTime` words that time ("25m ago") and says when it
changes, `placeholder(for:)` what an empty newest message shows. `membershipItem(for:)` gives a
thread of the open server's menus, or the split thread's, Join Thread or Leave Thread (disabled while archived);
`join(thread:from:)` and `leave(thread:from:)` send the menu's `ThreadLocation`, and a failure
waits in `membershipError`, in Discord's words, until `dismissMembershipError()`.
`messageActions(for:copy:)` gives a list its `MessageActionsModel`: what a message's hover bar
(`bar(for:shift:)`, the longer row with Shift held) and menu (`menu(for:)`, in groups) list, as
`MessageActionItem`s (the action, the official client's words, an SF Symbol, enabled, destructive)
in the official client's order, and `perform(_:on:shift:from:)` for a click (`from`: the bar or
the menu). The orders are three
tables in the model (`barOrder`, `shiftBarOrder`, `menuOrder`) that name every action, also
those whose feature isn't built; one switch (`Offer.has`) says which show, from `Store.messageActions`, asked
every time. A list's `actionsVersion` goes up with a batch that may change what its messages allow
(the user, the guild, its members, roles or channels, a DM's channel), and the macOS bar asks
again then. Today: Reply (`ComposerModel.startReply`, Shift as it is at the click; a message the
user can edit has it in the Shift row only), Copy Text, Copy Message Link (the link is the core's,
`Store.messageLink`), Mark Unread, Create Thread, View Thread, Edit (the list's
`EditModel.start`), Delete (a failed send at once, without a request; Shift at the click deletes
at once; otherwise `SessionModel.deleteQuestion`, a `MessageActionsModel.DeleteQuestion` with the
row and, from the menu, the Shift tip, until `answerDeleteQuestion(_:)`; a refusal waits in
`messageActionFailure`), Pin and Unpin (Shift at the click at once; otherwise
`SessionModel.pinQuestion`, a `MessageActionsModel.PinQuestion` with the row, the official words
and, for Unpin, its protip as a `MessageTip`, until `answerPinQuestion(_:)`, the message's deletion
or a pin or unpin elsewhere; nothing changes before the gateway says so; a refused pin is the
official alert for its `PinError` in `messageActionFailure`, a refused unpin the one "The Pin Is
Stuck!" with Try Again in `messageConfirmation`, whose `destructive` is false), and Retry for a
failed send. `markUnread(from:)` (the item, the button, an Option-click) puts the list's
new messages line over the message at once, asks `Account.markUnread`, and on a refusal puts the
line back and leaves one `messageActionFailure` on the session, in Akari's words, until
`dismissMessageActionFailure()`; a mark the core says was replaced (`MarkOutcome.replaced`: an
ack, another mark, another device or a READY took its place) puts the line back without an
alert, unless a later mark has the line by then. The line goes back to where Discord has it: the
newest mark it took (`MarkOutcome.marked`), else the position from before the unanswered marks or
a newer one a READY brought meanwhile, whatever order the answers come in.
A thread's starter row has an empty bar and menu and marks nothing, as in the official client:
the core offers nothing for it, and the model adds no Copy Text.
A row's `reactions` (`ReactionRow`, `nil` without any, with "Show emoji reactions" off, and on a
forum post's first message) are its pills in Discord's order: each a `ReactionPill` (the emoji,
plain and super reactions counted together, `mine` when either is the user's), with `adds` (the
add button: the core's `react`) and `toggles` (a click counts: `toggleReaction`). A list reads a
page's reactions in one read, and on `MessageReactionsChanged` only the reactions of that row
(`TimelineChanges.reacted` tells such a row from a reloaded one). `MessageListModel.reactions`
is the list's `ReactionsModel`: `toggle(_:on:from:)` adds the user's reaction or takes it back
through the core, which changes the store at once and undoes a refusal itself; a refusal for
too many reactions closes the open emoji picker, then is the official alert in
`messageActionFailure`, a blocked or forbidden one
counts in `SessionModel.refusedReactions` (the host's stand-in for the official client's
shake), the rest stay quiet. `quick(for:from:)` are the three quick reactions a place offers
(the core's `quickReactions`: the recently used ones the user may use there, filled from 💯, 😆
and 💖; before the user's first reaction the starter list's 💯, 👍 and 👎; with "Show emoji
reactions" off only a forum post's bar, `.forumToolbar`, has them),
and `menu(for:)` Add Reaction's submenu (up to twelve: the usable recently used, then the quick
ones), each with whether it is the user's already. A pill's, a quick reaction's and a tab's
`name` is the emoji's short name (`:thumbsup:`, from `emojiShortcode`, the picker's names; a custom
one's `:name:`), and `ReactionPill.spokenName(of:)` the same for VoiceOver ("thumbsup"). `tooltip(of:on:)` is a
pill's tooltip in the official client's words; `pointerEntered(_:on:)` asks for its three names
after half a second, once per message and emoji, kept while its row stays in the list;
`tooltipChanged` says when they arrived, and a
change of the message's reactions or a new session drops them. `MessageActionsModel` offers Add
Reaction (the host lists `quickReactions(for:shift:from:)` in the bar and `menuReactions(for:)`
in its submenu), View Reactions and, where the core
allows removing others' reactions, Remove Reactions (`removableReactions(for:)`,
`removeReactions(of:on:shift:)`) and Remove All Reactions; a removal waits in
`SessionModel.messageConfirmation` for `answerMessageConfirmation(_:)` unless Shift was held.
`SessionModel.viewReactions(of:)` opens `reactors` (`ReactorsModel`): the message's emoji by
count as `tabs`, the chosen one's users a hundred at a time (`loadMore()`, plain reactions then
super reactions), `remove(_:)` for a row's ✕, the list kept and refreshed when the reactions
change, closed by the session once the message has none. A forum post's bar carries its first
message's reactions (`PostBar.reactions`, `defaultReaction`, `reacts`, `toggles`,
`pillsShown(width:)`), and a forum card its one reaction (`ForumModel.Card.reaction`,
`ForumModel.react(_:on:)`).
`ReactionsModel.openPicker(for:from:)` opens the emoji picker on a row's message (`nil` where
Add Reaction isn't offered, and with "Show emoji reactions" off unless a forum post's bar,
`.forumToolbar`, opens it; one at a time), an `EmojiPickerModel`: its `sections` (Frequently
Used from the core's `recentReactions`, read once at the open, each of the user's servers from
`customEmojiSections`
with its icon, and `EmojiCatalog.groups`, Unicode's nine groups with an SF Symbol each), the
`selection` the arrow keys `move(_:)` over a grid of `columns` (9), `select(_:)` for the
pointer, `jump(to:)` for a section's button, `search(_:)` per keystroke (the core's
`searchEmoji` on Akari's runtime; the newest answer wins), `pick(_:keepOpen:)` (reacts through
`ReactionsModel.add`, which never takes a reaction back, from where it was opened, and closes
unless Shift was held; a locked item is never picked), `detail(of:)` for the footer, and
`onChange` (lay out again, or reveal the selection) and `onClose`. Emoji of one person show
(`Item.glyph`, from the record's `skinTones`) and react in `skinTone`, the store's
`skinTone()`, read again on `EventBatch.skinToneChanged`; `toneChoices`, `toneGlyph` and
`toneButtonLabel` are the hand button's list in the official order and words, driven by
`openTones()`, `moveTone(_:)`, `chooseTone(_:)` (kept through `Account.setSkinTone`) and
`closeTones()`, with `.tones` in `onChange`. `quick(for:from:)` and `menu(for:)` give their
emoji in the tone too, named as the official client names them there (`:thumbsup::skin-tone-3:`). It closes itself when its
message, channel or server goes or reactions stop showing (not when a forum post's bar opened
it), and reads its sections again, the
selection kept, when a server's emoji (`EventBatch.emojisChanged`), the servers, a member, the
user or its channel change; Frequently Used then only drops what `emojiAccess` no longer offers
and takes a custom emoji's access anew. `EmojiCatalog.newest` is the newest emoji version this Mac's emoji
font draws whole (15.0, what macOS 14 draws, and each later version Core Text draws as one
picture each), the `newest` every core read of Unicode emoji takes.
A row's `reply` (`ReplyLine`, `nil` unless its shown message answers one) is what the line over
a reply shows: the answered message's state (`ReplyTarget`), `author` for the small avatar,
`name` with its "@" when the reply mentions them, `content` (the one-line `RichText` with
`edited`, or the official client's words as a placeholder), `leadingSymbol` and
`trailingSymbol` (SF Symbols), `jumps` (not once deleted, nor when the store no longer has the
answered message's channel: a failed reply outlives it) and a label for VoiceOver.
`MessageListModel.jumpToTarget(of:)` is the line's click: `jump(to:)` in the list, loading
around a message that isn't loaded, or `SessionModel.jump(to:in:)` for a message of another
channel (a starter row's original: the open list of that channel, else the channel opens and
jumps in `open()`; if that jump doesn't land and the list has no rows, `open()` loads the
newest messages). When the jump left the present, `replyReturn` names the reply and
`returnToReply()` goes back and ends it once it landed (a failed load leaves it); any other
jump ends it. `shownJump` is the last jump a view
scrolled to, so a view made later doesn't repeat it. `replyingTo` is the message the pending
reply answers. `SessionModel.escape(from:)` takes the pane the key was pressed in: that pane's
edit ends first, then its pending reply, then the other pane's edit and reply, then an open New
Thread form closes, and nothing else happens; `MessageListModel.escape()` ends its own edit
and reply the same way.
The session tells the core which lists the window shows (`Account.setOpenChannels`: the open
channel or forum and the split thread), from the setters of `messages`, `forum` and `split`, so
every way a list goes says so: a channel marked unread stays unread until its list goes, whatever
`reading` does meanwhile (scrolling, the window losing key, a reconnect). A navigation that
changes the lists in steps (another channel or place, a thread from beside a forum to full view,
a restore, a batch that closes a channel) names them once, when it is done, and the lists being
read after them: a list that stays open through it is never left out on the way, so it keeps its
mark. `close()` names none.
`threadsButtonParent` is the channel the header's Threads button browses (a text or
announcement channel, or a thread's parent of those kinds); `openThreadBrowser(of:as:)` opens
its `ThreadBrowserModel` as the popout or the modal ("See all threads"), which another channel or
`closeThreadBrowser()` closes; the core hears which channel's browser is open
(`Account.set_browsing`), so a reconnect keeps its threads, and `refocusChannel()` gives the
channel's composer the focus a closed browser leaves (not over a split's). The browser's `sections` are Discord's ("9 joined threads", "2
other active threads", "older threads", empty ones left out) with rows (name; the newest
message, "No recent messages", "Started by" with the owner, or "Last active", each with its
time; faces from the member preview and "+N" or "50+"); `open()` loads the first page of
older threads (only while none is loaded) and `loadMore()` the next, with READ_MESSAGE_HISTORY
(`canSearch`); `setQuery(_:)` and `submit()` search on Enter, the latest text winning over a
search still running, `results` holding the found rows until the field is cleared, a failed
search changing nothing; `showsSpinner` and `isEmpty` say what shows instead.
`open(browsed:beside:)` is a row's click (full width, closing the channel's split) or
Shift+click (beside its channel), and `moreActiveThreads(of:)` the channel list's "More Active
Threads" (`ThreadPeek`): up to three active threads the list doesn't show; while `peek(at:)`
names the channel it shows for, `peekedThreads` follows the store.
`pinsChannel` is the channel whose pins the header's pins button shows (the open message
list's: a text or announcement channel, a thread, a DM or a group DM; not the system DM),
`pinsUnread` its dot and `pinsDisabled` the age gate in front of it; `togglePins()` (the button, ⌘P)
opens `pins`, its `PinsModel`, or closes it (neither while `showsModal`: a question about a
message, an alert, the reactions window, the Threads browser's modal or the media viewer is up),
`togglePins(of:)` (a pin line's "pinned messages") opens the line's channel first, and another
channel or the Threads browser closes it.
`PinsModel.open()` acks the channel's pins and leaves the first page to the core
(`Account.loadPins`, which asks Discord only when the list needs it); `phase` says what shows:
the spinner, the `rows` (the pinned messages as `MessageListModel.Row`s, the newest pin first, a
reply with its line), the empty state in the official words for a channel or a conversation
(`emptyText`, `protip`) or, *Akari*, the failed first page with `retry()`, which `offersRetry`
also offers under the rows where a first page or a reload failed while rows show and no more
are to come (the spinner under the rows in its place while it loads); a load asked while one
runs (a new session meanwhile) asks the core once more after it. `reachedEnd()` (the list's end
came near) loads the next page while Discord has more and the last page came and moved a row,
`loadMore()` ("Load more messages", `offersMore`) also after a failed one, `loadingMore` the
spinner under the rows. `jump(to:shift:)` jumps in the channel's list and closes the popout unless
Shift is held; `unpin(_:shift:)` is a row's ✕ (`canUnpin(_:)`: the core's `unpin`), the question
or at once with Shift, `unpinning` the rows whose ✕ is busy until Discord answers.
`toggleInbox()` (the title bar's Inbox button, ⌘I) opens `inbox`, its `InboxModel`, or closes it
(neither while `showsModal`); the inbox, the pins popout and the Threads browser take each other's
place, and the core hears the inbox close (`Account.setInboxOpen`), which keeps a page's worth of
rows. A new `InboxModel` tells the core its filter at once, so no frame shows another server's
cards; `open()` tells the core the inbox shows and leaves the first page to the core
(`Account.loadMentions`), and no later page is asked before it. `phase`, `rows` (each a
`MessageListModel.Row` with the list's notice context, so a poll's result reads as the list's
line, and the channel's `Header`: its name, the server and the category or parent, "N Members"
for a group, the server's icon, the avatar or the group's icon), `hasMore`, `loadingMore`,
`offersMore`, `offersRetry`, `reachedEnd()`, `loadMore()` and `retry()` work as the pins popout's,
with the official empty state (`emptyTitle`, `protip`) and, *Akari*, a failed page told apart
from it; while Discord has more, "Try Again" asks for the next page. A row behind an age gate the
user hasn't agreed to (`hidesAccessories`) keeps its text alone, a lone link's included.
`jump(to:shift:)` goes to the message where it lives (`SessionModel.jump(to:in:)`; a voice or
stage chat's opens its server) and closes the inbox unless Shift is held; `remove(_:)` is the ✓,
which takes the row at once, before the core hears of it, and keeps it out until Discord
answered; neither marks anything read. `setFilter(_:)` keeps an `InboxFilter` (@everyone, roles,
all servers) in `AccountMemory.inboxFilter`, for every account on the device as the official
client keeps it, and asks for the new filter's first page; `offersServerFilter` says whether the
menu has "Include all servers" (only in a server). "This server" follows the open server, and at
home turns into all servers, saved.
`threadForm` is the open channel's "New Thread" form (`ThreadFormModel`), in the split view's
place: `openThreadForm(in:from:location:)` (a message's menu, the browser's Create and its empty
state's "Create Thread", nothing where `threadCreation(in:)` or `Store.canStartThread` allows
nothing) goes to the channel, closes its split and the browser, and moves the composer's text into
an empty form; `openThreadFormHere()` is ⌘⇧⌥N (the open channel, or a thread's parent), and
`canCreateThreadHere` says whether it has a form to open. Each channel has one form model while
the session lasts, so a late answer reaches what the user sees; opened again for another message
it follows that one (also while its thread is being created), and it keeps `name`, `isPrivate`
and `message` per channel, the name only for the same message. It follows its message's edits,
and a deleted message leaves a form for a thread without one, both texts kept. A form whose
channel no longer allows its thread closes, keeping what's typed. `escape()` closes it before anything
else but an open edit or a pending reply, keeping what's typed; `closeThreadForm()` does the same and `discardThreadForm()` forgets it
(the X, once the user said so; `hasText` says whether to ask). `submitThreadForm()` checks the
fields (`nameError`, "Thread Name is required" without a message; `messageError`, "Starter Message
is required." or too long), creates the thread with the name typed, else the message's
(`ThreadName.derived(from:)`, Discord's rule; "Thread" without text), shows it beside the channel
with its composer focused unless the user went elsewhere meanwhile, and sends the first message
there; a refusal keeps everything and leaves `alert` (Discord's dialogs, and "Thread may exist"
when the answer was lost) or a name error. The form's
`privateMode` follows the permissions (`enabled`, `privateOnly`, `disabled`, never from a message),
`slowmode` is the parent's for new threads. Someone else's thread from the form's message turns the
form into that thread, its message the thread's draft. In a
thread, a row's `starter` is set for
its first message when it started from one in the channel: the row draws `shown`, the
parent's message, once loaded; `notice` says it couldn't be loaded; while it's fetched the
timeline leaves the row out. `jumpToOriginal(of:)` is a loaded starter's Jump, its one control:
`SessionModel.jump(to:in:)` with the original's channel and ID; other rows have none.
`MessageListModel.threadOwner` names who started the thread,
from the store or from a loaded message of theirs.
`MessageListModel.jump(to:)` is the jump a pin's "a message" makes: it loads the messages
around the message unless the loaded ones reach it and no other load is placing the list, then
counts a `messageJump` for the view to scroll to; the requests that cancel a jump to unread
cancel it too, and the later of the two jumps wins.
A list the session replaces, also on a channel switch, starts no more loads, and a jump to
unread it is still loading doesn't land. The view calls `open()` when the message area appears
and whenever `messages.channelId` changes, which is what `.task(id:)` does. When the area
reappears, the same channel is opened again; that views its window again, or loads the latest
page if the window is empty or stale, and either way a jump to unread that an earlier list of
the channel started doesn't land:

```swift
MessageList(model: messages)
    .task(id: messages.channelId) { await messages.open() }
```

### The event loop

`SessionModel.start()` subscribes to the store, reads, connects, then runs one loop on the
main actor. `next()` waits off the main actor, and each batch is applied synchronously
before the next `next()`: to the session first, then the guild, channel and message lists.
Every model sees the same events in the same order.

A batch becomes an `EventBatch`, the IDs it touched per kind. A list model re-reads its ID
list once when the batch touched it, then reads records only for new and changed IDs. A page
that replaced the window names none of its messages (`clearedWindows`; an around page always
replaces it), so the message list then reads all of its rows. Events
that a model's first read already shows change nothing, so a model created mid-stream
converges to the store without duplicates. `BadgeChanged` and `GuildBadgeChanged` make a list
read only those badges (`channelBadges`, `guildBadges`), and the DM list its `unread` order.
The batch also keeps, apart from its messages, the messages whose reactions changed
(`reactionsChanged`, per channel), the messages replies answer that changed
(`replyTargetsChanged`, per the target's channel), the channels whose pins dot changed
(`pinsUnreadChanged`), the channels whose notifications were added or cleared
(`notificationChannels`) and whether the app badge moved (`appBadgeChanged`). A message list
reads again only the rows whose reply answers a changed message, the composer ends a pending
reply whose message was deleted, and the New Thread form rereads its source's line; a list
rereads the reactions of the rows a reaction change names, and its `ReactionsModel` and the
reactions window follow it too. The session rereads the pins
dot of the header's channel (`pinsUnread`) when the batch names it, a mute or a join, and the
open popout's `PinsModel` rereads its list on `pinsChanged` (also its pinned replies' lines on
`replyTargetsChanged`), asks for a list a new session left unloaded, and acks again on
`pinsUnreadChanged`, asking the core for the list then too (a pin the gateway couldn't place).
The open inbox's `InboxModel` rereads its list on `mentionsChanged`, a new session, an age gate,
the display settings, a reply's target, a change to a channel of a row's server (or of the DMs),
the server or the user's roles there, and any user's change (a row's text and reply line name
people), and asks for a list left unloaded; `pendingLoad` is the load a change asked for, which
tests wait on.

Swift cancellation doesn't reach Rust, so the loop closes the subscription when its task is
cancelled: by `close()`, or by releasing the session without calling it.

### Stable row keys

The app's message table diffs `MessageListModel.rows` by their keys. When Discord confirms a
pending message, its row keeps the pending ID as its key for as long as the message stays in
the window, and the row's message carries the confirmed ID. A confirmation then reloads that
one row instead of removing and inserting it.

## Presentation

Rules every Apple app shows the same way, so they live here rather than in the app:

- `MessageTimeline` turns `MessageListModel.rows` into table items: a divider before each
  local day and where author groups start, by the rule in `docs/ui/message-list.md` (a thread's
  starter and a message with a thread are groups of their own), wrapped
  in edge items when asked: `.edge(.older)` and `.edge(.newer)` where more history lies beyond
  the loaded messages (the app shows placeholder rows there), `.edge(.beginning)` where the
  channel begins. Without rows only `.edge(.older)` is left, standing in for messages that
  aren't loaded yet.
- `TimelineChanges` diffs two timelines by item keys into the removed, inserted and reloaded
  indexes a table or collection view applies, so a list never reloads as a whole. A
  confirmation keeps its row key (above) and reloads one row.
- `Message.formatted` (the parsed content, UTF-16 offsets into `content`) and
  `Message.mentionsMe` come from akari-ffi; the app renders them (`docs/ui/markdown.md`).
  `MentionText` says what a mention shows, including Akari's words for names that can't be
  resolved and the neutral placeholders shown before a server's lists load. `TimestampText`
  formats `<t:…>` timestamps in the system locale and time zone, gives the full date for
  their tooltip, and says when a relative one next reads differently. `TrustedLinks` keeps the
  hosts whose masked links open without asking, per account, in the session's memory
  (`SessionModel.trustedLinks()`); lists of one account share their hosts. Logging out and an
  expired session forget them with the account's spot (`AccountMemory.forget`), and a list
  made before that stores nothing more.
- `Message.notice(in:)` is a system message's sentence in Discord's wording and
  `noticeParts(in:)` the same in parts: the actor, other names and bold text (`strong`), the
  links Akari can follow (a thread, a message to jump to, a channel, a server), "threads",
  "pinned messages", the text between. Both take a `NoticeContext`: the reader, where the
  line is (channel, thread, forum post, group DM, DM) and what the store knows that the line
  names. `nil` is a message people write, an empty list a kind Discord shows no line for.
  A list's rows carry their context, `Row.isHidden` marks the empty ones, and the timeline
  leaves them out. `Row.authorName` is the header's name; it and the people a line names
  follow one rule, the display name (the global name, else the username); `Initials` gives the letters a
  server or avatar without an image shows; `Channel.opensMessageList` says which channels
  have a message list.

Notifications and the Dock go through two protocols, so tests and CI never reach the system:

- `NotificationPresenter` is the system's notification centre as Akari uses it: the
  authorization (`NotificationAuthorization`), the request for it, `post(_:)`,
  `remove(identifiers:)` and `removeAll()`. A `PostedNotification` carries the identifier (the
  message), the thread identifier (the channel), the title, the body, whether it sounds, the
  avatar's file (the presenter's from then on) and its `NotificationRoute` (account, channel,
  server, message), which travels in `userInfo`; `NotificationRoute(userInfo:)` is `nil` for a
  notification that isn't Akari's. `SilentPresenter` posts nothing and is never allowed: the
  default.
- `DockTile` is the app icon's badge label (`NSApp.dockTile` on macOS).
- `NotificationText.body(of:context:)` words a record's body as the official client does: its
  words for forwards, stickers, polls, voice messages and uploads, a system message as the
  client's notification words it (`SystemMessageUtils.stringify`, not the list's line; none
  where the client has none, so no banner), and the content's spans joined as the client's
  unparse writes them (markdown as typed, names in isolates, each spoiler once). Times follow
  the context's calendar.
- `NotificationPreferences` are the client's device settings (desktop notifications, sounds,
  the unread badge), all on by default, in `AccountMemory.notificationPreferences` for every
  account on the device.

`LoadLog` writes the `load` category's lines (`-AkariLog load` on macOS): one per page with
where its time went (including `parse`, the runtime's markdown parse for the page), and one
per channel open. The formats are here, so every Apple app logs
the same lines; the app adds the render time it measures.

## Images

The core hands out files (`Account.image(_:)`, `docs/protocol/cdn.md`); AkariKit decodes and
plays them (`docs/ui/images.md`):

- `ImageCache` (`session.images`, main actor): `image(spec)` decodes the file for an
  `ImageSpec` (a key, the box's pixels and its `fit`: covering the box for avatars and icons,
  the whole picture inside it for emoji and stickers) at those pixels off the main actor, never
  above the source, refusing sources over 64 MP from the header; keeps the result in
  two LRUs bounded in bytes (identity images 16 MB, media 48 MB); shares one source call between
  concurrent asks and cancels it with the last waiter; asks once more for a file the system
  purged; `cached(_:)` answers synchronously; `pin`/`unpin` keep what a box shows;
  `dropUnpinned` (a memory warning) and `dropMedia` (a hidden window, from
  `setWindowVisible`). `animation(spec)` gives an `AnimationSource` (frames, delays, loop count)
  for the animated form, its download cancelled with the task. `retryFailed()` (the session,
  each time it comes online) posts `retryFailedNotification`: boxes whose image failed ask again.
- `MotionPolicy` (`session.motion`, from the store's display settings and
  `setReduceMotion`): `plays(place, context)` for each place's rule (avatars on hover; emoji,
  stickers and GIFs by their settings and visibility), always false while the window isn't key
  or the app isn't active (`session.focused`).
- `FramePlayer` plays a `FrameSource` (an `AnimationSource`) into a callback on one
  `AnimationClock` (a 60 Hz timer that runs only while a player is registered): each frame
  decoded at the box's pixels off the main actor, shown at its delay, loops honoured, the last
  frame kept; `prepare()` decodes ahead, and a start decodes nothing it already has. Frames
  that fit the budget (24 MB) are all kept and the clock alone says which shows. Past it only a
  window of four frames ahead of the picture is kept, decoded in order from the file (a 286 MB
  GIF plays from 3.5 MB of frames), and the picture never passes a frame that isn't decoded:
  a decoder slower than the delays plays slow and in order, it never stands still; a frame
  that doesn't decode is passed over. The decoder sleeps while the window is full; a released
  player ends it.
- `ImageLog` (`-AkariLog images`): why an image or an animation doesn't show, and an
  animation's frame index as it plays, by key (`ImageLog.name`), never by link or file.
- `AnimatedFormatProbe.install()` runs once at launch: `current` is `.webP` where ImageIO
  composites the shipped fixture right, `.gif` where it doesn't (macOS 14) or until it ran.
- `ExpressionPopoutModel` (`session.expressionPopout(target, in:)`): a clicked custom emoji's,
  Unicode emoji's or sticker's popout, its content (`ExpressionPopout`) decided by the official
  client's rules from the store (`ExpressionStore`: the user's servers and their emoji, the Nitro
  tier) and Discord's answers (`ExpressionLookups`, 5 s for an emoji's source);
  `ExpressionTarget.card` is its hover card (`ExpressionCard`).
- `PlaceholderCache` (`session.placeholders`): Discord's thumbhashes as small images, decoded
  once each, the oldest going past 512.
- `FileSize.text` words a file's size as the official client does; `FileType.symbol` picks a
  file row's symbol by extension.
- `MessageListModel.revealedMedia` and `shownSensitive` hold the session's spoiler reveals and
  eye toggles (`reveal(media:)`, `toggleSensitive`); `originalURL(_:)` asks the core for a
  fresh link. `SessionModel.ageGate(of:)`, `agreeToAgeRestricted(in:)` and `leaveAgeGate()`
  run the age gate; a gated channel is never read.
- `ImageKey.canAnimate`: an `a_` hash, an animated emoji, an APNG or GIF sticker.
  `sameSubject(as:)`: the same user, server, group, emoji or attachment, whatever the hash.

## Tests

`FFISmokeTests` use the real XCFramework without network. The view model tests use the fakes
in `Tests/AkariKitTests/Fakes`: subclasses of the generated classes made with UniFFI's
`init(noHandle:)`, which keep their state in memory and record every call and read;
`FakeClient.prepare` fills a new account's store before its session starts. `FakePresenter`
is a notification centre that records each request, post and removal and answers the
authorization a test picks, and can hold posts; `FakeDockTile` records every label. The
Keychain tests use the login keychain with a new service name per run and delete their items.

Settings in tests live in `MemoryDefaults`, never in a `UserDefaults` suite. Each suite a test
removes holds one of cfprefsd's file descriptors for seconds, and a loop of test runs once used
them all up: the real app's settings could then be neither read nor written until cfprefsd was
restarted. A test fails if a test file in AkariKit or the macOS app creates a suite.
