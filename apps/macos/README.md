# Akari for macOS

The first Akari app: a SwiftUI shell with an AppKit table for the message list, on the
shared `AkariKit` package (`apps/apple/AkariKit`) and akari-ffi's XCFramework. It needs
macOS 14 or later.

So far it has the login screen (QR code, email or phone and password, two-factor codes,
new-location confirmation) and the main window: a centered title naming the server or DM
(drawn by `TitleBar` over the native title bar, whose own title stays set but hidden), the
server rail (the user's order, with folders, unread pills and mention badges, and the DMs
with mentions under Home), a server's channel list (muted channels dimmed, "hide muted
channels" followed, unread rows bright with their counts, a collapsed category keeping
its unread and mentioned channels, and joined threads under their parent, hung from a spine
with branches), the DM list at home, the channel header (a thread's with its channel's name,
which opens the channel), the user panel, the message list with formatted messages (a thread's
start with its owner, its starter message, the "started a thread" line with its link, a pin's
line, which jumps to the pinned message, and the thread box under a message with a thread or a
"started a thread" line, hung from its connector, with its live count, newest message and
time, which opens the thread beside it), the split view (`SplitPane.swift`: the thread on the
right of its channel, docked after a draggable gap or floating over a narrow page, with its own
header, list and composer; `docs/ui/layout.md`), the thread header's and the split's "…"
(`ThreadMenu`: Join Thread or Leave Thread, Open in Split View or Open in Full View) and a
thread row's menu, the Threads browser (`ThreadBrowser.swift`, `ThreadBrowserContainers.swift`:
the header's Threads button and its popout, the "See all threads" modal, and the channel list's
"More Active Threads" in `MoreActiveThreads.swift`, each a panel attached to the window,
`ChildWindows.swift`; `docs/ui/thread-browser.md`), the cursors (`docs/ui/cursors.md`), the
composer (a locked thread's banner), editing a message in its row and deleting one after the
official question (`docs/ui/edit-delete.md`), pinned messages (`PinsPopout.swift`: the header's
pins button with its dot, the popout from the button, ⌘P and a pin line's link, its cards with
Jump and ✕; Pin and Unpin with their questions; `docs/ui/pins.md`), the inbox's recent mentions
(`InboxPopout.swift`: the title bar's Inbox button, ⌘I, the popout with the filter menu and the
Mentions tab, cards with the channel, Jump and ✓; `docs/ui/inbox.md`), avatars and icons in every
place (`docs/ui/images.md`), and a
message's attachments with their covers and the age gate (`docs/ui/attachments.md`), and its
embeds: cards, media alone, galleries, GIFVs and the video pill, with their covers
(`EmbedView.swift`, `docs/ui/embeds.md`), the media viewer (`Viewer/`, `docs/ui/viewer.md`), and
notifications with the Dock's badge (below, `docs/ui/notifications.md`). Voice and settings come
later.

## Images

- `ImageLayerView` (`Shared/`) shows one image as a layer: it asks the session's `ImageCache`
  at the box's pixels on the window's backing scale once it has a size in a window (a table's
  cells get theirs after joining), sets the decoded bitmap as contents on whole backing pixels
  of the window (1:1, never resampled), clips with the layer, cancels its ask when the box shows
  something else or leaves the window, asks again when the scale changes or the cache says
  failed boxes may retry, and plays the animated form through AkariKit's `FramePlayer` while its
  owner says so. A box recycled for another subject clears at once; the same subject's new
  picture keeps the old until the new decoded. It draws nothing and tracks no pointer. `RemoteImage` wraps it for SwiftUI (`UserAvatar`, `ConversationAvatar`,
  the rail's `GuildIcon`), fed through the environment (`imageEnvironment(session)`: the cache,
  the motion policy and whether the window is key and the app active).
- The message list's cells get the cache with the table's state; the controller's hover
  decides which group's header avatar plays, by the policy, as it decides the cursor, and per
  row whether its custom emoji and stickers play (the settings, how much of the row shows, the
  100 nearest the bottom for emoji, the row's hover).
- A custom emoji is a text attachment whose cell only takes room (`MessageText.EmojiBox` on
  the character; the cell is as wide as the box and no taller than the font's ascent, so string
  drawing and the view agree on heights); `MessageLayoutManager.blocks()` places each box on its
  line and `EmojiOverlay`, above the text view (the selection's fill is opaque), hosts an
  `ImageLayerView` on it, `:name:` as its fallback text. A
  message's stickers are a `StickerRow` of `StickerView`s (160, 8 apart) in the cell's stack
  under the text; a Lottie or failed sticker shows a box with a symbol and a caption
  (`docs/ui/emoji.md`). Emoji and stickers fit inside their box (`ImageFit.contain`).
- Over an emoji or a sticker the list's authority shows the hand (`MessageTextView.expression(at:)`;
  a sticker is a button) and `ExpressionHoverCard` its card after 300 ms, a borderless child
  window that takes no mouse events; a click (the text view's, once its tracking ends without a
  selection) opens `ExpressionPopoutPresenter`'s panel in `ChildWindows` beside the item.
- A message's attachments are an `AttachmentsView` in the cell's stack right under the text:
  `MediaTileView`s in a flipped mosaic laid out by `AttachmentsView.layout` (PR A's layout
  functions, fitted to the text column; the cell's height adds the same layout's), then
  `FileRowView`s. A tile is a button over an `ImageLayerView` (the media tier, Discord's fade),
  the placeholder layer under it and an overlay view above it (covers, the spoiler pill, our
  GIF badge, Play, the spinner), with the eye and ALT buttons on top; the controller decides
  which GIF plays, the hand over what clicks, the hovered tile, the alt popover, and asks the
  media of rows within a screen above and below (`prefetchMedia`). `MessageCell.cover` applies
  the session's reveals to the core's cover. A gated channel's `MessageArea` shows
  `AgeGateView` and never opens its list.
- The media viewer (`MediaViewer`) is a key `ContainerPanel` attached over the whole session
  window, following its size: `ViewerView` draws the scrim and holds `ViewerStage` (a
  `MediaTileView` at the fitted box, zoomed by resizing it so the image asks again at more
  pixels, capped by `ImageLayerView.maxPixels`; an `AVPlayerView` for videos; hidden
  `ImageLayerView`s asking the neighbours), the top bar, Close, the arrows and the strip, laid
  out by `ViewerLayout` from Discord's numbers. The panel hands the arrows and Space to the view
  before a video's player sees them, and the view swallows the app's shortcuts but ⌘Q and ⌘H.
  `ViewerActions` saves, copies and opens the original. The table's controller owns one viewer
  and opens it from tiles and embeds through `MessageListActions.viewer`.
- A loading or failed avatar shows the `avatarPlaceholder` disc; a server's icon is drawn
  alone (`ServerPicture`: the rail, the folder minis, the title bar), its initials' tile only
  without an icon or after a failure. Images live in `~/Library/Caches/<bundle>/Images` (`CacheDirectory`).
- `ReadingSignals` also feeds the system's Reduce Motion to the session, and `Launch` runs
  AkariKit's `AnimatedFormatProbe` once (WebP or GIF for animations on this Mac).

## Messages and the composer

- **Sending:** Return sends; Shift+Return and Option+Return add a line, and so does Return
  inside an open code block; Return while an input method is composing commits the composition.
  The composer grows to half the message area, keeps a draft per channel for the session, counts
  down from 200 characters left, and holds a message back during a slowmode cooldown
  (`docs/ui/composer.md`).
- **Pending and failed messages:** pending ones are dimmed; failed ones are red with "Retry" and
  "Delete", and the reason shows under the composer.
- **Replies** (`docs/ui/replies.md`): Reply in the hover bar and the menu starts one, Shift at
  the click without the ping. `ReplyBarView` is the band in the composer's card ("Replying to
  Name", the "@" switch, ✕); the answered row is tinted meanwhile, and Escape cancels the reply
  before it marks anything read. `ReplyLineView` is the line over a reply (the small avatar or
  the badge, the name, the text on one line as a `PreviewLineView`, symbols), `ReplySpineView`
  the elbow beside it; both are buttons the list's pointer authority lights together, and a
  click jumps to the answered message, which flashes. The line's height never depends on its
  text, so a message that is edited, deleted or loaded later only redraws its replies' rows; a
  relative time in the line is one more date for the list's timer, which rebuilds that line
  alone. A failed reply's "Not sent" line names the deleted message only for a row with
  `replyRefused`.
- **Reactions** (`docs/ui/reactions.md`): `ReactionRowView` is the row of pills under a message
  or a system line, `ReactionPillButton` one pill (the emoji drawn by `EmojiGlyphView` or a
  custom one's `ImageLayerView`, the count as a layer that rolls) and `ReactionAddButton` the
  button at its end; all are buttons the list's pointer authority lights, with the not-allowed
  cursor over pills that only show. The row's frames come from the counts alone, so its height
  is known before the cell exists. A row whose reactions alone changed keeps its cell
  (`TimelineChanges.reacted`): the pills change in place and the row's height is noted inside
  the same update that keeps the reader's place or the bottom. The hover bar has the quick
  reactions before its buttons (`QuickReactionButton`, a custom one's `ImageLayerView`); Add
  Reaction, in the bar, at a row's end and in a post's bar, opens the emoji picker; the
  message's menu has Add Reaction's submenu (its emoji drawn beside their `:name:`, then "View
  More"), View Reactions and the two removals, whose question is an alert of the session's
  window. `ReactorsPanel` is the reactions window, a key
  panel over a dimmed window like the Threads modal. A forum post's bar (`PostBarCell`) has
  its reactions at its left, and a card its one reaction as a chip over the card
  (`ForumCardReaction`). A reaction Discord refuses without words plays the alert sound.
- **The emoji picker** (`docs/ui/emoji-picker.md`): `EmojiPickerPresenter`, owned by the list's
  controller, shows `EmojiPickerView` in a key `ChildWindows` panel beside its opener (left of
  the hover bar, right of a button) over a clear shield, and keeps the message's row lit with
  its bar while it is open. The view follows its `EmojiPickerModel`: `PickerSearchField` keeps
  the keyboard's focus and hands the arrows and Return to the model, `EmojiStripView` has a
  button per section and lights the one at the grid's top, `EmojiGridView` lays out
  `EmojiGridLayout` with views only for the cells that show (`EmojiGlyphView` for Unicode, an
  `ImageLayerView` for custom emoji), the selection, the headers and the pinned one, and
  `EmojiFooterView` names the selected emoji. `SkinToneButton`, right of the field, opens
  `SkinToneListView` over itself, with a `ToneShield` under it for a press elsewhere; the field
  hands it the keys while it is open. `EmojiPickerRenders` draws it at 2x with
  `TEST_RUNNER_AKARI_RENDERS=1`.
- **History:** older pages load before the top is reached and newer ones near the bottom while
  older messages are shown; the text being read never moves when a page lands, an edit
  changes a message's height or a message is deleted. A bar above the composer jumps to the
  present, and so does Escape, from the list or the composer (`docs/ui/message-list.md`); in the
  split view Escape does it for both lists (`PaneTables` reaches both tables).
- **Editing and deleting** (`docs/ui/edit-delete.md`): Edit in the bar and the menu, and Up
  arrow in an empty composer, open `MessageEditorView` in the row in the text's place: one per
  list, owned by the table's controller and hosted by the edited row's cell, a `ComposerTextView`
  on TextKit 1 in the composer's box, the counter, a refusal's reason and the hint line
  (`EditorHint`, its links `EditorLink`). The row's height comes from the editor's own measure
  (`height(width:)`), noted on every change of the text (after the counter came or went) while
  the reader's place is kept; the controller scrolls the row into view on opening, keeps the
  caret's line in sight, puts the focus back after the row's updates and tells the model whether
  the editor has it (`EditModel.editorFocused`). A saved edit is dimmed until Discord takes it, a
  delete until it answers. "(edited)" carries the edit's date as its tooltip after the text, under a
  code block and after the accessories. Delete in the Shift-held bar and the menu asks
  `MessageQuestionView` (a key panel over the dimmed window, `MessageQuestion.swift`, which, unlike
  the other panels, stays while another of Akari's windows has the key) unless Shift is held;
  its message is a `MessagePreviewBox`, the non-interactive `MessagePreviewView` in the official
  box, which the thread form shows selectable. The view asks any `MessageQuestion`: Delete's,
  Pin's and Unpin's, each with its words, its tip and its confirm button's color (`PanelButton`:
  the brand's, gray or red).
- **Pins** (`docs/ui/pins.md`): `PinsButton` in `ChannelHeader`, after Threads, is selected while
  the popout is open, carries the dot (`SessionModel.pinsUnread`) and is disabled behind the age
  gate; View > Show Pinned Messages (⌘P, in place of File > Print, `PinsCommands`; disabled while
  one of the session's modals is up, the Threads browser's modal and the media viewer among them,
  and doing nothing under any sheet or modal window) and a pin line's "pinned messages"
  (`akari://pins`) toggle it too. `SessionView` shows `PinsPanel` in a
  key `ChildWindows` panel under the button over a clear shield, as the Threads popout, framed by
  `PinsLayout` from Discord's numbers; `PinsPopoutView` is the header and the list, the spinner,
  the empty state with `PinsFooter`'s protip, or Akari's failed state, whose words and Try Again
  also stand under the cards after a failed reload (`PinsWords`). A `PinnedCard` holds a
  `PinnedPreview` (the list's row in a non-interactive `MessagePreviewView`) and, while the
  pointer is over it, Jump and the ✕ (a `CardIconButton`, busy while its unpin runs), also the card's
  VoiceOver actions; Shift at the click is read through `clickModifiers`. `ScrollEnd` asks for
  the next page near the list's end. Pin and Unpin come from the bar and the menu through the
  list's `MessageActionsModel`; their question is a `MessageQuestionView` over the popout, and
  `ChildWindows` gives the key back to the popout when it goes (`keyPanelAbove`). `PinsRenders`
  draws the popout, the questions, the button and the bar at 2x with `TEST_RUNNER_AKARI_RENDERS=1`.
- **Inbox** (`docs/ui/inbox.md`): `InboxButton` at the title bar's trailing edge (`TitleBar`'s
  trailing slot, 12 from the window's edge; the title bar is transparent, so it takes clicks) is
  selected while the popout is open; View > Show Inbox (⌘I, `InboxCommands`, with ⌘P's checks)
  toggles it too. `SessionView` shows `InboxPanel` in a key `ChildWindows` panel under the button,
  right-aligned, over a clear shield as the pins popout, framed by `InboxLayout` from Discord's
  numbers. `InboxPopoutView` is `InboxHeader` ("Inbox", `InboxFilterButton`'s menu of checkable
  items from `InboxFilterButton.items(_:)`, the one `InboxTab`) over the spinner, the list, the
  empty state or Akari's failed state (`InboxEmptyState`). An `InboxCard` reuses the pins card's
  chrome and `PinnedPreview` (a system message as the list's line, through
  `MessagePreviewView.show`) under `InboxChannelHeader` (the server's icon at 30, the avatar or
  the DM list's `GroupIcon`, the channel's symbol and name, its place, a click that jumps, then
  Jump and ✓ as `CardIconButton`s); the filter and the cards' buttons share `SecondaryIconFace`,
  Shift at the click is read through `clickModifiers`, and the list pages as the pins popout's. `InboxRenders` draws the popout at 2x with
  `TEST_RUNNER_AKARI_RENDERS=1`.
- **Times** (today's time, "Yesterday at", day dividers) follow midnight, time zone and locale
  changes.
- **Formatting** (`docs/ui/markdown.md`): `MessageText` builds a message's attributed string
  from `Message.formatted`, once per message, revealed spoilers and relative text, shared by
  the height pass and the cell. `MessageTextView` shows it with TextKit 1, and
  `MessageLayoutManager` says where code boxes, quote bars, pills and spoilers' backgrounds go;
  `MessageDecorations`, kept behind the text view, shows them as layers (see Performance), and
  the layout manager draws only hidden spoilers' covers over the glyphs. A code block's padding
  at the text's top or bottom is the text view's own (TextKit 1 leaves paragraph spacing out
  there). Heights come from `TextMeasurer`, which measures with string drawing: it breaks lines
  as TextKit 1 does at half the cost.
- **Spoilers** are covered until clicked; a revealed one stays revealed until the channel is
  left. Assistive apps get a hidden one as "Spoiler", in the value, the selection, ranges and
  RTF, and as a link element of that name that reveals it; the text view makes its own link
  elements, since NSTextView's carry the hidden text. Look Up finds nothing on a hidden one.
- **Links:** a plain URL opens in the browser; a masked link asks first, in Akari's words, with
  a box to trust its host for the account (`LinkConfirmation`). A link to a channel Akari
  knows, and a channel mention, open that channel, in another server too. Only the schemes the
  parser links open (http, https, discord, steam, mailto, tel, sms).
- **Copy:** Cmd+C copies what the selection shows, as plain text (`bold and @name`). A
  message's context menu has "Copy Text", which copies its markdown.
- **Mentions of the user** tint the row; relative timestamps count down on one timer for
  the list, which waits while the window is hidden or minimized and goes with the list.

## Connection

- A bar under the title bar says when Akari is connecting, reconnecting or offline; quick
  reconnects don't show it. A session closed by an error shows the error with "Reconnect",
  which opens a new session from the token in memory, without reading the Keychain. A
  rejected token returns to the login screen.
- Before the Mac sleeps the session disconnects, and it reconnects after it wakes
  (`NSWorkspace` notifications), since the gateway's own timers don't notice a sleep. A wake
  and a restored launch also open a REST connection ahead of the first message load (a
  `GET /api/v9/gateway` without the token), so that load doesn't pay the TLS handshake.
- Akari → Log Out deletes the token from the Keychain first and shows the login screen at
  once; the session is then ended on Discord in the background. If the Keychain item can't be
  deleted, the session stays open and an alert says why. If Discord doesn't confirm the
  logout, the login screen says the session may still be active.

## Notifications and the Dock

- `UserNotificationPresenter` (`App/UserNotifications.swift`) posts AkariKit's notifications on
  `UNUserNotificationCenter`: the author's avatar as an attachment, the default sound or none,
  the route in `userInfo`; taking one back removes it whether it shows or is still being
  added. `NotificationDelegate` shows them while Akari is in front too and hands a click to
  `AppModel.openNotification`; `AppDelegate` sets it as the centre's delegate in
  `applicationWillFinishLaunching`, so a click that launches Akari is heard. `AppDockTile` sets
  the Dock icon's badge.
- They need no entitlement or provisioning profile: App Sandbox allows local notifications. The
  "communication notifications" that would show the sender's avatar as the icon would need both.
- Permission is asked once, the first time a session is online. macOS treats the Debug build
  (`app.akari.Akari.dev`) and the Release build (`app.akari.Akari`) as two apps: each asks once
  and has its own entry in System Settings › Notifications.
- The main window never closes, as the official client's on macOS: its close button and ⌘W
  leave full screen, else hide Akari as ⌘H does (`MainWindowClose`, which sits in front of
  SwiftUI's window delegate and hands it everything else). ⌘Tab, the Dock icon or a
  notification's click bring it back, and the session goes on meanwhile. A click or a Dock click
  while the window is minimized shows it through `openWindow(id: "main")` from the window's own
  environment (`AppDelegate.attach`); before the window's content is there, SwiftUI's own reopen
  shows it.
- Why nothing shows is logged under subsystem `app.akari`, category `notifications`:

```sh
log stream --predicate 'subsystem == "app.akari" AND category == "notifications"'
```

## Building

Building needs full Xcode (not just the Command Line Tools) and
[XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`).

```sh
apps/apple/build-ffi.sh --host-only   # akari-ffi's XCFramework and Swift bindings
xcodegen generate --spec apps/macos/project.yml
open apps/macos/Akari.xcodeproj
```

Run `build-ffi.sh` again after akari-ffi changes, and `xcodegen generate` after
`project.yml` changes or files are added. The Xcode project is generated, so it isn't
committed: `project.yml` is its source.

## The icon and the logo

`assets/app-icon.svg` is the source of the app's icon and of the logo inside the app.
`make-icons.swift` derives both, and its outputs are committed:

- `Akari/AppIcon.icon`, an Icon Composer document: the master's color as the fill and its logo,
  where the master places it, as the one layer. Xcode renders every size macOS needs from it:
  the Liquid Glass icon on macOS 26 and later, and for macOS 14 and 15 a flattened one in the
  classic grid (an 824-point rounded square in the 1024 canvas, with its shadow).
- `Akari/Assets.xcassets/AkariLogo`, the logo alone in the master's square, as a vector template
  image: the rail's home button and the title bar's home tile draw it in their foreground color.

```sh
swift apps/macos/make-icons.swift   # needs only Xcode's Swift
```

Run it after changing the master; CI checks that the committed files match. There is no
`AppIcon.appiconset` of PNGs: since Xcode 26.1 the older systems' icon comes from the `.icon`
file, and a PNG set of the same name is left out of the build.

## Signing and the Keychain

Akari keeps the login token in the login keychain. The keychain lets an app read an item
only if the app's code signature matches the one that saved it. An ad hoc signature
("Sign to Run Locally") changes with every build, so macOS then asks for access to the
token after every rebuild. A development certificate keeps the signature stable:

1. Xcode → Settings → Accounts: add your Apple ID. A free Apple ID works; Xcode creates an
   "Apple Development" certificate for your personal team.
2. Copy `Config/Local.xcconfig.example` to `Config/Local.xcconfig` (not committed) and put
   your team ID in it. The team ID is shown in Xcode's account settings.
3. Run `xcodegen generate` again and build.

Without `Local.xcconfig` the app still builds and runs, signed ad hoc, with the prompts.
The app uses App Sandbox with outgoing network connections and the files the user picks in a
save panel, and nothing more, so it needs no provisioning profile.

Debug builds and the test host are `app.akari.Akari.dev`, with their own container (settings
and cache) and their own Keychain service, `app.akari.dev.tokens`; a Debug run logs in
separately. Release builds are `app.akari.Akari` with `app.akari.tokens`.

## Tests

```sh
xcodebuild test -project apps/macos/Akari.xcodeproj -scheme Akari -destination 'platform=macOS'
```

The tests run inside the Debug app (a hosted test bundle, `app.akari.Akari.dev`), which
starts nothing under tests: no client, no Keychain and no network. Their settings live in
`MemoryDefaults`, never in the app's defaults or a suite. The logic the iOS app will share
lives in AkariKit and is tested there with `swift test`.

The suites run while someone works at the Mac, so they stay out of the way (`TestHost`): the
host is an accessory app (no Dock icon, no menu bar) that hands the focus back when launching
activates it, and never activates or makes a window key by itself. Every test window comes from
`TestWindow` (`AkariTests/TestWindow.swift`): transparent and beyond every screen's frame, where
it still lays out, draws into bitmaps, hit-tests and takes sent events; the host's own window is
hidden the same way, and the app's child windows follow theirs out of sight. CI rejects a test
window made any other way; the performance probe, which measures an on-screen window and only
runs when asked, makes its own with `TestWindow.visible`. A test that truly needs the screen or
the app active is tagged `.onScreen` and `.enabled(if: TestWindow.screenTests)`; it runs on CI,
and locally only when asked for:

```sh
TEST_RUNNER_AKARI_SCREEN_TESTS=1 xcodebuild test -project apps/macos/Akari.xcodeproj -scheme Akari -destination 'platform=macOS'
```

Nothing in the tests posts a notification or asks for permission: the host builds no app and
never sets the centre's delegate (`LaunchTests`), the presenter's request is built and checked
without the centre and its calls go to a stand-in (`NotificationCentre`, `FakeCentre`), and the
Dock's badge goes to a stand-in tile. `LaunchTests` and
`NotificationDelegateTests` read `UNUserNotificationCenter.current()`, which posts and asks
nothing. `WindowChromeTests`, which own the host's window, close it with the hide swapped for a
stand-in: the window stays, as it was. A smoke test posts a real notification, with the avatar,
and takes it back, only when asked and never on CI. On its first run it asks for the Debug
build's permission and waits up to two minutes for the answer; the banner stays for 3 s:

```sh
TEST_RUNNER_AKARI_NOTIFICATION_SMOKE=1 xcodebuild test -project apps/macos/Akari.xcodeproj -scheme Akari -destination 'platform=macOS' '-only-testing:AkariTests/UserNotificationPresenterTests/theSystemsCentreShowsAndRemovesANotification()'
```

## Logs and launch time

The `-AkariLog <filter>` launch argument sends akari-core's logs to stderr, in every build.
The filter has tracing's syntax: `akari_core=info` shows the gateway's milestones with their
durations, `akari_core=debug` more. The logs hold event names, IDs and durations, never
message content, names or tokens.

- **Xcode:** Product → Scheme → Edit Scheme… → Run → Arguments, tick
  `-AkariLog akari_core=info`, run. The lines show in Xcode's console, e.g.
  `INFO akari_core::gateway::connection::task: gateway connected connect_ms=290`.
- **Terminal:** `Akari.app/Contents/MacOS/Akari -AkariLog akari_core=info`.

`-AkariLog scroll` turns on the message list's scroll log instead (category `scroll`, in Xcode's
console and the unified log): the clip origin, its allowed range, the rows' height, the
elasticity and whether a live scroll is running on every bounds change, plus each scroll the
app makes itself, each request for an older or newer page, and each time the list keeps the
reader's place while rows change above it ("compensates": the rows removed, inserted and
reloaded above, the height delta, y before and after, and whether a live scroll ran). Numbers
only. Combine them as
`-AkariLog akari_core=info,scroll`; a second `-AkariLog` argument would replace the first.

`-AkariLog images` (category `images`, also on stderr beside akari-core's lines) says why an
image or an animation doesn't show and follows the ones that play: a failed image and an
animation that didn't start with the reason (over the size cap, not available, the file has one
frame, …), each GIF as the motion rule starts or rests it (in the list with the window key, how
much shows, hover, the GIF setting and Reduce Motion; in the viewer by its key state and the
app's), an animation's start (frames,
size, the box's pixels), its frame index once a second while it plays, and a frame that didn't
decode. Keys are Discord's IDs, never links or file names. For a GIF that won't play:
`-AkariLog akari_core=debug,images`; akari-core's `akari_core::media` lines say what was asked
of the proxy and the CDN and why an ask ended without a file.

`-AkariLog load` (category `load`) logs one line per history page and one per channel open,
with channel IDs, counts and durations only:

```text
channel 1234 latest page 1: queued 86 ms, limited 0.0 ms, headers 370 ms, connection reused,
  body 1.3 ms, 69755 bytes, decode 0.7 ms, parse 0.2 ms (50 parsed), store 0.1 ms, read 0.1 ms,
  render 44 ms for 50 rows, shown after 524 ms; 50 messages; no limit headers
channel 1234 opened: rows from the network after 544 ms
channel 1234 opened: rows from disk after 24 ms, fresh after 380 ms
```

- **queued:** behind an earlier request for the same channel, or a warm-up still connecting.
- **limited:** waiting for Discord's rate limits (a bucket reset, a 429 pause, the global
  limit); zero when nothing had to wait.
- **headers:** from sending the request until the response headers, over all attempts; with
  "new connection", DNS, TCP and TLS are part of it.
- **body:** reading the body; **bytes** is its size after decompression.
- **decode:** JSON into messages; **store:** into the channel's window, under the store's lock.
- **parse:** the messages' markdown, parsed on Akari's runtime before they enter the window
  (the page's new messages and, on a first page, the disk cache's copy shown before it), with
  how many were parsed; ones parsed before aren't parsed again.
- **read:** AkariKit reading the window and the new messages; **render:** the table update
  that inserted the page's rows (row heights included), with how many; a message arriving
  meanwhile isn't counted. **held … for live scroll:** how long a scroll past the top held the
  page back (it lands when the bounce ends). **shown after:** from the load's start until the
  frame with the rows was committed.
- **remaining, reset:** Discord's `X-RateLimit-Remaining` and `-Reset-After`, or "no limit
  headers".
- A failed page says `failed after N ms:` and the error's kind; Discord's message isn't logged.

akari-core logs the same stages itself at `akari_core::load` (debug, stderr; the parse as
`prepare_ms` and `prepared`), and new REST connections at `akari_core::rest` (debug, with their
connect time). `akari_ffi::content` (debug) logs a line whenever a read had to parse a message a
load had parsed and the cache dropped since (a miss: the channel ID and the count); live
messages parsed when read aren't logged.

### Comparing a page load with the official client

1. Same Mac, same network, same channel, one after the other. Akari runs with `-AkariLog load`.
2. In Chrome, open the official web client logged in as the test account, then DevTools →
   Network, filter `messages?limit`.
3. Scroll up in each client until five older pages have loaded.
4. For each request, Chrome's Timing tab against Akari's line:
   - Queueing and Stalled ≈ `queued` + `limited`;
   - DNS Lookup, Initial connection and SSL ≈ the connect time of a "new connection";
   - Request sent and Waiting for server response ≈ `headers`;
   - Content Download ≈ `body`.
   The Size column shows the bytes on the wire against the page's size (compression), the
   Protocol column `h2` or `h3` (Akari speaks h2; a browser on h3 can connect faster).
5. Write down the medians only. Never export a HAR file: it holds the token.

The app logs its launch milestones once each, in milliseconds since process start, to the
unified log (subsystem `app.akari`, category `launch`): app started, client created, token
loaded, cache restored, session started, first message load started and finished, first
channel rendered, first fresh page rendered (the first page from the network on screen), READY
in the app. Xcode's console shows them too. In zsh, `log` is a builtin, so call the
tool by its path:

```sh
/usr/bin/log stream --predicate 'subsystem == "app.akari" AND category == "launch"' --level info
```

Memory and idle CPU of a running Release build, as measured for the PR bodies:

```sh
pid=$(pgrep -x Akari)
vmmap --summary "$pid" | grep -E 'Physical footprint'
top -l 13 -s 5 -pid "$pid" -stats pid,cpu | awk -v p="$pid" '$1==p {n++; if (n>1) {s+=$2; c++}} END {printf "%.2f%%\n", s/c}'
```

## Performance

What the Performance and cache milestone found, so later changes don't bring it back:

- **Drawn rows cost memory.** The placeholder rows used to draw themselves into a bitmap; one
  of them is at least one and a half views tall, and at launch it was most of the memory peak
  (Release, restored channel: a peak of 112–125 MB, 69 MB of it graphics memory, for about a
  second). They are plain colored layers now (peak 45 MB). A view that overrides
  `draw(_:)` gets a bitmap as large as itself, so large rows shouldn't.
- **Long messages bring in a GPU renderer for a second.** AppKit has views that draw about
  40,000 pt² or more (text fields included: a message of three lines or more at usual widths)
  rendered by Core Animation's Metal renderer. While such views are drawn, as when paging or
  opening a channel, the renderer's working memory of about 64 MB counts in Akari's
  footprint as graphics memory, released about a second after the last one. That is the
  paging peak (recorded: 161–169 MB, 74 MB of it this, 76 MB between pages). Its switch, the
  undocumented `CAEnableMetalWhippet`, makes it worse: the CPU fallback keeps uncompressed
  bitmaps, and in the probe's paging the peak rose from 159 to 175 MB and memory stayed at
  170 MB instead of settling at 73 MB.
- **Buttons are expensive to build.** On current macOS every `NSButton`'s `sizeToFit` runs a
  SwiftUI layout pass. Each message cell built a hidden "Not sent." line with two buttons;
  it's built only for a failed message now, which made building a row about four times
  cheaper (the first page's frame went from 56–60 to 37–41 ms in Release). A reply's line and
  its spine, two buttons among nine views, are built the same way, for the first reply a cell
  shows (`CellBuildingTests`).
- **No fixed height may be required in a cell.** While the table moves row views during an
  update, a cell can sit in a row of another height for a moment; a required height then
  conflicts, and AppKit logs a long message on that frame. Cell heights come from the
  controller (`heightOfRow`); the cells' own height constraints are priority 999 and only
  serve the tests' Auto Layout oracle.
- **What's left in the first page's frame** is mostly Auto Layout of the new rows; only manual
  layout in the cells would cut it.
- **Message formatting draws as little as it can.** A view's bitmap covers what it draws, so a
  code box drawn full width by the text view pushed a code message past the 40,000 pt² above;
  and AppKit keeps text drawn in one color as a one-byte mask, but in full color as soon as a
  second color or a fill is drawn (20 copies of a paragraph: about 1 MB, 12.5 MB with one
  pill). Code boxes, quote bars, pills and spoilers' backgrounds are therefore layers behind
  the text (`MessageDecorations`), and the text view draws only glyphs and hidden spoilers'
  covers. Colored mentions and links still need full color.
- **Formatted rows are built and measured on the main thread**, once per message (shared by
  the height pass and the cell): on fully formatted pages the first page costs about 1.6× a
  plain one. Building a page's text off the main thread is the next step if pages landing in
  a fling ever hitch.
- **A new list waits for its size.** SwiftUI updates a list before it sizes it, while its
  column has AppKit's default width of 100 pt, where formatted rows cost several times as
  much to build and measure; a channel the user returned to paid for every row twice. The
  controller holds that update until the list has a width. A message's text view never
  scrolls the list either: NSTextView scrolls its insertion point into view when layout
  resizes it, which moved a pinned list off its bottom.

`AkariTests/PerformanceProbe.swift` measures the table offline (no account, synthetic
messages, a window on screen) and only runs when asked:

```sh
TEST_RUNNER_AKARI_PROBE=1 xcodebuild test -project apps/macos/Akari.xcodeproj -scheme Akari \
  -destination 'platform=macOS' -only-testing:AkariTests/PerformanceProbe
```

It prints `PROBE` lines: frame times of a fling with pages landing, the first page's time, and
the footprint. `TEST_RUNNER_AKARI_PROBE_TEXT=formatted` shows only formatted messages
(`FormattedSamples`), `=realistic` plain ones with every fourth one of the markdown corpus's
realistic messages (`CorpusSamples`). Swift Testing runs the probe's tests in no fixed order, so
for footprints run one at a time, e.g.
`-only-testing:'AkariTests/PerformanceProbe/flingThroughPagesThatLand()'`.
`TEST_RUNNER_AKARI_PROBE_PAUSE=4` pauses at each phase so `footprint` or `heap` can look at the
test host, e.g.
`footprint --pid "$(pgrep -x Akari)" --sample 1 --sample-duration 40`, which splits the
footprint by kind (malloc, CoreAnimation, graphics).

Recording the real app (Release, signed with an Apple Development identity, which carries the
`get-task-allow` entitlement Instruments needs):

```sh
mkdir -p ~/akari-recordings
footprint -p Akari --sample 0.5 --sample-duration 150 > ~/akari-recordings/footprint.txt
xcrun xctrace record --template 'Animation Hitches' --attach Akari --time-limit 60s \
  --output ~/akari-recordings/hitches.trace
xcrun xctrace record --template 'Allocations' --attach Akari --time-limit 120s \
  --output ~/akari-recordings/alloc.trace
```

The app marks its own work as Points of Interest (`page lands`, `row heights`,
`message cell made`, `page requested`, live scroll start and settle), which Instruments shows
beside its tracks. Delete recordings after use: they come from a real account.

## Disk cache

Each account's state and its recently viewed channels' newest messages are kept in
`~/Library/Containers/app.akari.Akari/Data/Library/Application Support/Akari/Cache` (Debug
builds: in `app.akari.Akari.dev`'s container), one
`<user id>.sqlite` (with `-wal` and `-shm`) per account, excluded from backups. What it holds,
when it's written and when it's deleted: [cache.md](../../docs/protocol/cache.md). Quitting
waits for a last write, at most about a second.

- **Its logs:** `-AkariLog akari_core::cache=info` (counts, sizes and durations only).
- **Its size:** `du -ch ~/Library/Containers/app.akari.Akari/Data/Library/Application\ Support/Akari/Cache/*`.
- **Deleting it by hand:** quit Akari, then delete the directory's files. The next launch
  starts from the network, as without a cache.

## Theme

View → Theme switches between Dark (the default), Light and Match System. The colors are the
tokens of `docs/ui/theme.md`.

Text sizes and weights come from `TypeScale` (`Akari/Theme/TypeScale.swift`), one style per
kind of text at a 16 pt base, as listed in `docs/ui/typography.md`. Views take their fonts
from it, never a size of their own; glyphs inside icons size with their icon.
