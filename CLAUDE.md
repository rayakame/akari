# Akari

Akari is a native, extremely resource-efficient third-party Discord client. macOS comes
first, then Linux (GTK4/libadwaita), later iOS and Android, eventually Windows.

## Product goal

Discord users must be able to switch to Akari with zero relearning. Layout, navigation,
interaction patterns and keyboard shortcuts closely mirror the official Discord client,
implemented with native controls so the app feels at home on each platform.

## UI/UX requirements

- **Layout** mirrors Discord: server rail on the far left (DMs/home on top, server
  icons, folders), channel list with categories, message area in the center, optional
  member list on the right, user panel at the bottom left.
- **Behavior** mirrors Discord: unread and mention indicators, pings, replies, threads,
  reactions, embeds, attachments, typing indicators, jump to unread, message grouping by
  author and time, hover actions on messages, context menus.
- **Keyboard shortcuts** match Discord where the platform allows it: Ctrl/Cmd+K quick
  switcher, Alt+Up/Down channel navigation, Escape marks read, Up arrow edits the last
  message, and so on.
- **Themes**: dark by default with colors close to Discord's, plus a light theme.
- **No Discord assets**: no Discord logo, icons, illustrations (Wumpus), sounds or the
  gg sans font. Use platform icons (SF Symbols on Apple, Adwaita icons on Linux,
  Material icons on Android) and system fonts. Akari has its own name and app icon.
  What Discord's CDN serves is content, not an asset: avatars, server icons, emoji,
  stickers, attachments, embed media and the default avatars (`embed/avatars/{index}.png`)
  are fetched at runtime like any profile picture and cached like every image. Nothing of
  Discord's is bundled: no file of Discord's in the repo, the app or the test fixtures, no
  copy made at build time; images that exist only in Discord's client bundle (`/assets/…`:
  the system bots' avatars, the group DM defaults) stay out.

Reference notes on Discord's layout, behavior and shortcuts live in `docs/ui/`.

## Repository layout

This is the intended layout. So far `akari-core` has the wire models, gateway decoding, the
shared `DiscordClient` with both login flows (email/password and QR code), the token
storage trait, the gateway connection (zstd-stream, heartbeats, resume, rate-limited
sends), the state store (`akari_core::state`, which also keeps the user's settings: server
folders and order, mutes and notification settings; and the read states, with unread dots
and mention counts per channel and server) and `Account`, which keeps the store
current from the gateway, ends timed mutes, loads message history and sends messages over
rate-limited REST, applying the message length limit and slowmode, a reply too (the message it
answers, with or without the ping, its pending row a reply at once, and Discord's refusal for a
deleted message told apart); it also acks what the user
reads (paced per channel, one request at a time, "now" message IDs from Discord's clock, not the
Mac's; threads with their flag) and marks channels and servers read, in bulk chunks, and a
channel unread from a message on (the official client's manual ack, the store changed at once and
set back on a refusal, the channel not read again while it stays open); it fetches a
thread's starter message when Discord leaves it out, and a thread a "started a thread" line names
that the store doesn't have; it keeps the threads THREAD_LIST_SYNC and messages bring, each
thread's live message count and newest message for its box, and joins and leaves threads; for
a channel's Threads browser it lists the active threads, loads the archived ones page by page and
searches threads by name; it creates threads, from a message or not, as the official client does,
with the parent's own slowmode for new threads; it keeps forums' settings and posts' tags, the open
forum's post list (frozen between refreshes, the new-post count, archived pages per tag filter,
search) and posts' first messages (post-data, 10 at a time, one request at a time), counts a forum
row's new or unread posts, says which cards are unread and which are new (made since the forum was
last read, never opened), and acks a forum being read at "now"; it asks Discord how many messages
are new in the open forum's opened posts (op 28, each post once per connection) and keeps the
counts with messages and acks, says what the user may post in a forum (the tags they may apply, a
required tag) and creates posts with the forum's slowmode, the user's own post read for its forum;
it keeps each message's reactions, counted live by the reaction dispatches on every copy of the
message, with an event and a read of their own, adds and takes back the user's own (shown at
once, one request per message and emoji for the latest wish, a refusal undone, Discord's refusals
told apart), removes others' for moderators and lists who reacted, page by page; it edits and
deletes the user's messages (the saved text on every copy at once, pending until Discord takes it,
Discord's text back with the saved one kept and the reason on a refusal; a delete dimmed until
Discord answers, then gone from every copy) and picks the message Up arrow edits; the emoji
picker's data (Unicode's emoji from the `emojis` crate with the short names Discord's users type,
up to what the host's font draws, the user's servers' emoji and whether and why not they may be
used in a channel, the user's own count of recently used reactions in the cache, the three quick
reactions and search, and the user's skin tone, saved to Discord's settings proto 10 s after the
pick as the official client saves it, with what text_and_images holds then, and flushed on quit); the messages replies answer in a store of their
own (loaded, deleted or not loaded, bounded per channel, kept current by edits and deletes);
whether a channel has pins the user hasn't seen (the pins dot), its pinned messages in a list of
their own (page by page by pin time, kept current on every copy of a message, shown but asked
again after a new session), pins and unpins (an archived thread opened first, Discord's refusals
told apart) and acks the pins the user saw; and says what the user may do
with a message (`MessageActions`: reply, edit, delete, pin, react, mark unread, copy its link,
create or view its thread, by the official client's rules); it classifies each live message once
for the badges and the notifications (its mentions, place, mutes and levels), reads the synced
status and quiet mode with their ends (a status chosen with `set_status` counting until the
settings name another), hears the main window's focus from the host (`client_app_state` in every
later request and the next Identify), counts pending incoming friend requests, decides which
messages notify by the official client's rule (@silent, mutes over mentions, Do Not Disturb and
quiet mode, the open channels while the window has focus, joined threads by their own level,
voice chats only on a mention, message requests and spam DMs never) and keeps up to twenty
records per channel with the client's title and body rule, cleared when the channel is opened,
acked anywhere, found read past them by a new session or focused again, a resume's replay
notifying once per channel after RESUMED and new forum and media posts named by their first
message; and computes the app badge (Discord's Dock number: the rail's mentions but those of low
importance, the DMs' unread messages and friend requests, else a dot); and it keeps the inbox's
recent mentions (pages of 25 under the filter the host keeps on the device, the first replacing
the list, live mentions by the official client's rule once a page was asked for, kept current on
every copy of a message, the ✓ and RECENT_MENTION_DELETE taking a row at once, the list not loaded
but its rows kept after a new session or a filter change, a page's worth while the inbox is closed,
no row of a channel the user may not see, and the age gate's text-only rows left to the host);
`akari_core::media` gets images: keys by Discord's
IDs, the size and form each box asks for (never fewer pixels than it covers on screen), downloads
without the token on a client of their own (eight at a time, newest first, one per image however
many ask), signed attachment links renewed in batches, each account's images on disk with LRU
eviction, Discord's placeholder decoder and media layout from sizes alone; the store reads the
display settings (`text_and_images`: spoilers, inline media, GIF autoplay, emoji and sticker
animation, whether reactions show, explicit content) with their event, keeps "0", "0000" and legacy discriminators
apart, and gives every user an avatar key (the avatar, else Discord's default avatar by the
client's index rule) and guilds and group DMs their icon's; it keeps which server each of the
user's custom emoji is from and asks Discord where other emoji and stickers are from (their
popouts); it says how each message's attachments show (the media mosaic or file rows, Discord's
order) and what covers each (a spoiler by `render_spoilers`, sensitive media by the user's
explicit and gore settings per conversation, media waiting for Discord's content scan, which the
account asks for in viewed channels and stops waiting for after 3 s), how its embeds show
(Discord's merge by link, promotion and filters, a card or the media alone, the link text hidden
under its one image, and the same covers, a spoilered link covering them all), and whether a
channel waits behind the age gate, with the user's agreement per server in the cache, and whether
a media or forum post hides download options, and gives a media post's thumbnail attachment;
`akari-cli` can log in, log out, connect, list guilds and channels, read, send (`send --reply`
answers a message) and tail messages with their reactions and what a reply answers, edit and
delete a message, react, take a reaction back and list who reacted, list a channel's pins, pin
and unpin a message, list what the emoji picker offers in a channel or search it, show where a
channel's unread state, mentions and pins dot come from, get an image as the app would for
a box of a given size, and print the notifications Akari would show in the official client's
words, with the Dock badge, the status and quiet mode, for a window with or without focus and
the channels it has open, and list the recent mentions and take one off (`mentions list|remove`).
`akari-ffi` exposes the client, both logins, `Account`, store reads, change events and the message APIs, including the send rules, the read calls and `end_session`, and images
(`PendingImage`, placeholders, layout, the records' image keys, a message's stickers and each custom
emoji span's key, the display settings, the skin tone and its write, attachments with their kind, size, placeholder, key,
place and cover, embeds with their text formatted by Discord's embed rules, the age gate and the
agreement, the hidden download options, forums: their settings, post lists, first messages, the
row's post count, the posts' new-message counts, what the user may post and creating a post, a
message's thumbnail), editing and deleting a message (its edit and its dimmed delete on the
record, Up arrow's pick), a message's reactions, reacting, a moderator's removals and who reacted,
the emoji picker's reads, what a reply answers (its preview on one line, formatted), sending a
reply, the pins dot, a channel's pins list, pinning, unpinning and acking pins, what the user may
do with a message and marking unread from one, notifications (the records with their title, body
rule and content parsed by the notification rules on read, each channel's IDs), the app badge,
the status, quiet mode and the window's focus, the inbox's recent mentions (the page with its state
and filter, the first and the next page, the ✓, the filter and whether the inbox shows), through
UniFFI, and `apps/apple/AkariKit` is a Swift package around its
XCFramework and generated bindings, with a Keychain token store, the view models (app,
login, session, server, channel, DM and message lists, the composer with its pending reply
(one per channel, the ping's switch, ended by the send, ✕, Escape and the answered message's
deletion), the edit of a message in its row (one per channel, kept with its text, Up arrow's
pick, nothing sent unchanged, an emptied one asking to delete, a refusal opened again with the
saved text and why) and the delete question, what the line over a reply shows and the jump to
the message it answers with the way back, the media viewer, the
forum page and its form for a new post, and what a message's hover bar and menu list: the
official client's order for the plain and the Shift-held bar and the menu's groups as values,
later features' places included, with Mark Unread moving the new messages line; a message's
reactions as pills (plain and super reactions counted together), a click that adds or takes back,
the quick reactions, a pill's tooltip names, the reactions window's emoji and users, the removals'
question, a forum card's and post bar's reactions, the emoji picker's sections, search,
selection and pick, a channel's pins for the popout (page by page, the empty state, a failed first
load told apart, the ack, the header button's dot) and Pin and Unpin with the official questions
and alerts), the message
timeline, the reading signal (what tells the core which channel the user reads, and whether the
main window has focus), notifications on the system's centre behind a presenter protocol (each one
the core keeps posted once, in its order, with the official client's words for the body and the
author's round avatar, taken back when the core drops it or the account ends, none while desktop
notifications are off, permission is denied or its prompt was dismissed, permission asked once a session is first online),
the Dock's badge behind a tile protocol (the number, else a dot), a notification's click (the
window forward and the channel opened, also for a click that launched Akari), the inbox
(`InboxModel`: the recent mentions page by page with each row's channel, the official empty state,
a failed first load told apart, the ✓ taking the row at once, Jump with Shift, nothing marked
read, the filter on the device for every account following the open server), and the
image tier (`ImageCache`: the core's files decoded at the box's pixels off the main actor in
two byte-bounded LRUs; `MotionPolicy`: whether an animation plays; `FramePlayer` and
`AnimationClock`: Akari's own playback, a long GIF from four frames at a time; `ImageLog`: why
an image or animation doesn't show; `AnimatedFormatProbe`: WebP or GIF per Mac, decided at
launch from an animated WebP shipped as a resource). `apps/macos` is the first app: Akari's icon and logo, derived from `assets/` by
`make-icons.swift` (an Icon Composer `.icon` and a vector template image), the login screen
(the logo in the QR code's middle) and the main window with the server
rail (the logo on Home, the user's order, with folders, unread pills and mention badges, and
unread DMs under Home), the channel and DM lists (muted channels dimmed, unread rows bright with the pill, channel
rows with their counts, joined threads under their parent), a
message list that loads history in both directions, with the "new messages" line and the unread
bar, the composer, and marking read with Escape, Shift+Escape and the context menus; avatars and
icons in every place (message headers, DM rows and the rail, the user panel, the title bar, a
DM's start, thread boxes, the browser's rows and facepiles, server icons over their initials)
as layers from the image tier, animated avatars playing on hover while the window is key; custom
emoji as image layers on fixed boxes in the text (jumbo at 48, `:name:` as tooltip, copy and
fallback; at the text's size in the one-line previews of thread boxes, the Threads browser and
forum cards) and stickers in a row under the text (Lottie as a named box), both fitting inside their
box and animated by their settings, visibility and the message's hover, with the hand, a hover card
and a click's popout (where an emoji or sticker is from, Discord's words); a message's attachments
under its text (Discord's mosaic from sizes alone with placeholders, the fade, the spinner, failure
and retry, GIFs by the motion policy, video posters, file rows, ALT buttons, spoiler and sensitive
covers with the eye, the media a screen away asked early), its embeds under them (Discord's card
with its rows, fields and thumbnail, media alone, galleries, GIFVs that loop by the motion policy, a
video's Play/Open Link pill, the link text hidden, the covers), the media viewer that a click on
an image, a video or a GIFV opens (a key panel over the window with Discord's scrim, fit and grid,
zoom at the pointer, pan, the arrows, keys and strip, the author and time, videos in AVKit, Save,
Open in Browser, Copy Image, Copy Media Link and View Details, the neighbours asked early) and the
age gate in place of a gated channel's list and composer; a thread
opens with its header ("# channel › thread"), its start and starter message (its one control,
Jump, opens the original in the parent channel), and a locked
thread's banner, system lines read as Discord words them, the "started a thread" line links to
its thread, a pin's line jumps to the pinned message, and a jump flashes its message (two
layers, the upper one blinking twice); a message
with a thread has the thread's box (count, newest message, time), which opens it, and a thread's
"…" and row menu join and leave it; the hovered message has the official client's hover bar (one
view of the list's controller over the rows, counted as its row where it overhangs the one above,
SF Symbols, the longer row while Shift is held, Retry and Delete on a failed send, More opening
the message's menu, the row lit while its menu is open), the message's menu has Create or View
Thread, Copy Text, Mark Unread and Copy Message Link in the official order, and an Option-click
on a message marks unread from it; a message's reactions stand under it as pills (the count
rolling in the key window, the user's own in the brand's colors, an add button at the end,
changed in place without rebuilding the row), a click adds or takes back, the hover bar has three
quick reactions, Add Reaction (the bar's, a row's add button, a post's React to Post, the menu's
"View More") opens the emoji picker beside it (search, a strip of sections, the grid with pinned
headers, the skin tone's hand, the arrows, Return and Shift, the row kept lit while it is open), the menu has
View Reactions (a window with the emoji by count and who reacted, a hundred at a time, with a ✕
where allowed) and, for moderators, Remove Reactions and Remove All Reactions after a question,
"Show emoji reactions" off hides the pills, the quick reactions and Add Reaction, and forum cards
and a post's bar show the post's reactions and the forum's default one whatever it says; Reply
in the bar and the menu starts a reply (Shift at the
click without the ping), with the reply bar in the composer's card ("Replying to Name", the "@"
switch, ✕), the answered row tinted and Escape cancelling it before anything is marked read; a
reply has the line about the message it answers over its header (the small avatar and the name,
the text on one line, the official client's words for a deleted or not loaded one, the spine),
whose click jumps to that message, and the bar over the list's bottom leads back to the reply;
Edit in the bar and the menu and Up arrow in an empty composer open the editor in the text's
place (the composer's box, Return saves, Escape cancels, the counter, the hint line's links, the
row following its height with the reader's place kept), a saved edit and a delete are dimmed
until Discord answers, "(edited)" has the edit's date as its tooltip, and Delete (the Shift-held
bar, the menu) asks the official question with the message in its box unless Shift is held;
the header's pins button with its dot, ⌘P and a pin line's "pinned messages" open the pins popout
(the channel's pinned messages in cards with Jump, which Shift keeps open, and ✕, page by page,
the official empty state and protip), and Pin and Unpin in the Shift-held bar and the menu ask the
official questions unless Shift is held, with Discord's alerts;
the header's Threads button, "See all threads" and the
channel list's "More Active Threads" show a channel's threads (the popout, the modal); the New
Thread form takes the split's place (a message's menu, the browser's Create buttons, ⌘⇧⌥N) and
creates threads; a forum's row opens its page (search, Sort & View, the tag filter, list and
gallery cards with the NEW badge and "(N New)", older posts, the "N New Posts" pill) and shows its
post count; a card opens its post beside the page (Shift+click alone), with the post's beginning
(its name and tags) and the bar under its first message (Follow, Copy Link, "Start the
conversation!"); the page's header row turns into the form for a new post (title, message, tags,
slowmode, Post); a media channel opens the same page as a gallery of 16:9 tiles; the core's
notifications show as banners on `UNUserNotificationCenter` (also while Akari is in front, the
avatar attached, the default sound, grouped by channel, the last launch's removed), the Dock icon
has the app badge, a banner's click brings the window forward on its channel, and closing the
window hides Akari as the official client does (in full screen it leaves full screen); the title
bar's Inbox button and ⌘I open the inbox popout (the filter menu, the Mentions tab, cards with the
channel's header, Jump, which Shift keeps open, and ✓, page by page, the official empty state); it
shows the
connection state and reconnects. akari-core also has the SQLite disk
cache (`akari_core::cache`): one file per account with the last session's state and recent
messages, which the macOS app restores before the gateway connects. `akari-markdown` parses
Discord's message markdown (the rules, a flat document with source spans, a source map, UTF-16
offsets, jumbo for up to 30 emoji, Discord's rule sets for embed text, for a reply's
one-line preview and for a notification's body, and a document cache); akari-ffi gives each message its parsed `formatted` text, parsed
on Akari's runtime through akari-core's message preparer hook; the macOS app renders it (styles,
code, quotes, lists, mentions, timestamps, spoilers and links), drawing boxes, pills and spoiler
backgrounds as layers behind the text. The other app folders contain only a README.

| Path | Contents |
|---|---|
| `crates/akari-core` | Discord gateway (WebSocket, zstd-stream), REST with rate limit handling, models, state store, SQLite disk cache, images from Discord's CDN |
| `crates/akari-markdown` | Discord-flavored markdown parser |
| `crates/akari-ffi` | UniFFI bindings only (Swift for macOS/iOS, Kotlin for Android) |
| `crates/akari-cli` | Terminal test client for developing the core |
| `crates/akari-bindgen` | UniFFI's Swift bindings generator at the workspace's UniFFI version (a build tool, run by `apps/apple/build-ffi.sh`) |
| `apps/apple/AkariKit` | Shared Swift package: logic and view models for macOS and iOS |
| `apps/macos` | SwiftUI shell + AppKit message list on AkariKit; the Xcode project is generated by XcodeGen from `project.yml` |
| `apps/ios` | Later: SwiftUI/UIKit, same XCFramework, uses AkariKit |
| `apps/android` | Later: Jetpack Compose on the `akari-ffi` Kotlin bindings |
| `apps/linux` | Later: gtk4-rs + libadwaita, uses `akari-core` directly |
| `docs/protocol` | Notes on the user-account Discord API (main reference: https://docs.discord.food) |
| `docs/ui` | Notes on Discord's layout, behavior and shortcuts that the apps mirror |
| `assets` | Akari's logo (white, on transparent) and app icon master as SVG; each app derives its own icon formats from them |

## Crate boundaries

```
akari-ffi  ──► akari-core, akari-markdown
akari-cli  ──► akari-core, akari-markdown
apps/linux ──► akari-core, akari-markdown   (later, as a workspace member)
```

- `akari-core` has no UI dependencies and does not depend on `akari-markdown`: it
  stores raw message content, and consumers parse it for display.
- `akari-core` emits fine-grained events/diffs, never whole lists.
- The wire layer (`akari_core::model` and the payload types in `akari_core::gateway`)
  mirrors what Discord sends and nothing else. UIs never see wire structs and the SQLite
  cache never stores them; the state layer (`akari_core::state`) converts them into its own
  memory-efficient types. Value types (`Snowflake<M>` with its markers and ID aliases,
  `Timestamp`, `Permissions`) and the integer enums (`ChannelType`, `MessageType`, …) are
  shared vocabulary the state layer reuses.
- `akari-ffi` contains bindings only; logic belongs in `akari-core` or `akari-markdown`.
- Dev-only cargo features (`capture`, which hands out the raw READY, `repeat-nonce`, which
  repeats a send with the same nonce, and `flags-only`, which leaves member lists out of op
  37) are enabled only by `akari-cli`. Cargo unifies features across a workspace build, so
  `cargo build --workspace` would compile `akari-core` with them for `akari-ffi` too: app
  builds always build `-p akari-ffi`, and CI checks that `-p akari-ffi` pulls in none of
  them, nor `insecure-test-endpoints` (plaintext test servers and short test timings), which only test suites
  enable as a dev-dependency.
- Swift and Kotlin apps reach Rust only through `akari-ffi`; the Linux app links the
  crates directly. How state crosses the boundary (records read by ID, ID-only events,
  Akari's own tokio runtime) is in `crates/akari-ffi/README.md`.
- The generated Swift bindings, the XCFramework and the macOS app's Xcode project are build
  outputs, never committed; neither is `apps/macos/Config/Local.xcconfig`, which holds a
  developer's team ID. The bindings stay in their own target (`AkariFFI`), because they
  don't compile with MainActor as the default isolation.

## Cross-platform requirements

Decided up front; changing them later is expensive.

- **TLS**: rustls everywhere (reqwest, tokio-tungstenite), never OpenSSL or native-tls.
  aws-lc-rs is the only rustls crypto provider. Certificates are verified against the
  OS trust store via rustls-platform-verifier. The gateway WebSocket uses the same
  rustls `ClientConfig` as REST, never tokio-tungstenite's default connector.
  `deny.toml` bans `openssl`, `openssl-sys`, `native-tls` and `ring`.
- **SQLite**: rusqlite, linking the system `libsqlite3` on Apple targets (macOS and iOS ship
  it) and with the `bundled` feature everywhere else. akari-core adds `bundled` for non-Apple
  targets; AkariKit links `sqlite3`.
- **Token storage** is not done in Rust. The core defines a trait / UniFFI callback
  interface that each host app implements (Keychain on Apple, Android Keystore,
  libsecret on Linux).
- **Suspend/resume**: the core handles frequent suspend/resume (mobile backgrounding):
  fast resume, fast cold start from the SQLite cache, explicit pause/resume API.
- **Targets**: every dependency must compile for macOS, Linux, iOS and Android. CI
  checks `aarch64-apple-ios` on a macOS runner and `aarch64-linux-android` via
  cargo-ndk with the runner's NDK.
- Versions and cross-platform features of external dependencies are pinned in
  `[workspace.dependencies]`. Member crates use `dep.workspace = true` and add only
  crate-specific features.
- The Android app must initialize rustls-platform-verifier from Kotlin before the core
  makes network calls.

## Rules

- Tokens must never be logged, printed, committed or written to plain files.
- No `unwrap()`/`expect()` in library crates (`akari-core`, `akari-markdown`,
  `akari-ffi`); clippy denies them outside tests. Every crate sets
  `[lints] workspace = true`; `akari-cli` allows `clippy::unwrap_used` and
  `clippy::expect_used` in `main.rs`.
- The toolchain is pinned in `rust-toolchain.toml` (exact version, rustfmt, clippy,
  rust-src, iOS and Android targets) and `rust-version` in `Cargo.toml` matches it.
  Bump both together; CI installs the toolchain from the file.
- Errors via `thiserror`, logging via `tracing`.
- `cargo fmt`, `cargo clippy -- -D warnings` and `cargo test` must pass.
- **Most important rule:** commits, pull requests and branch names carry no AI or tool
  attribution: no `Co-Authored-By` trailers for AI assistants, no "Generated with …"
  lines, no `claude/` branch prefixes, no AI tool files (`.claude/`, specs, plans) in
  the repo.

## Commands

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# CI's run of the same tests: nextest (process per test, JUnit) with coverage. Needs cargo-nextest,
# cargo-llvm-cov and `rustup component add llvm-tools`; .config/nextest.toml has the ci profile.
NEXTEST_PROFILE=ci cargo llvm-cov nextest --workspace --lcov --output-path lcov.info

# Cross-target checks (CI runs them; rust-toolchain.toml installs the targets).
# Locally, the iOS check needs the iOS SDK (full Xcode) once crates compile C code.
# cargo-ndk always needs an Android NDK: ANDROID_NDK_HOME or Android Studio's SDK.
cargo check --workspace --exclude akari-cli --exclude akari-bindgen --target aarch64-apple-ios
cargo ndk -t arm64-v8a check --workspace --exclude akari-cli --exclude akari-bindgen  # needs cargo-ndk

# akari-core without akari-cli's dev features, and the feature boundary apps rely on
cargo clippy -p akari-core --all-targets -- -D warnings
cargo tree -p akari-ffi -e features,no-dev -i akari-core   # must list no "capture", "flags-only", "repeat-nonce" or "insecure-test-endpoints"

# akari-ffi for Apple: the XCFramework and Swift bindings into AkariKit (needs full Xcode),
# then the package's tests. --host-only builds just this Mac's architecture.
apps/apple/build-ffi.sh
swift test --package-path apps/apple/AkariKit

# The macOS app (needs XcodeGen, `brew install xcodegen`, after build-ffi.sh)
xcodegen generate --spec apps/macos/project.yml
xcodebuild test -project apps/macos/Akari.xcodeproj -scheme Akari -destination 'platform=macOS'
# Its windows stay out of sight; with TEST_RUNNER_AKARI_SCREEN_TESTS=1 the .onScreen tests run too (CI does)

# Banned dependencies (needs cargo-deny)
cargo deny check bans
```
