# Notifications and the Dock

How Akari shows the core's notifications on the system's notification centre, what a click on
one does, and the number on the Dock icon. Which messages notify, the title and the body's rule
are the core's, in [notifications.md](../protocol/notifications.md); this file is how a host
presents them. Read from the official desktop client's code (0.0.427, web build 693686, the
modules named as there; "main 70527" is a module of the desktop app's main process); nothing
here was compared with a running client. AkariKit does it for every Apple app
(`NotificationsModel`, `AppBadgeModel`); the macOS app gives it the system's centre and the
Dock.

## A banner

- **Title:** the core's, such as `Mira (#general, Text Channels)`, with its isolates.
- **Body:** the core's rule in the client's English: "Forwarded a message", "Sent a sticker:
  wave", the content as the client's unparse writes it, and so on (the table in
  [notifications.md](../protocol/notifications.md#title-and-body)). A system message has words
  of its own ([below](#a-system-messages-banner)).
- **Picture:** the author's avatar at 128 × 128, drawn into a circle and attached as a PNG, as
  the client draws it (module 119622). A banner whose avatar hasn't come within 5 s goes without
  it.
- **Sound:** the system's default notification sound, none with sounds off.
- **Grouping:** the identifier is the message's ID (the client's `tag`) and the thread
  identifier the channel's, so Notification Center groups a channel's banners (module 119622).

*Akari:*

- *Not a "communication notification": the client hands the sender's ID, name and avatar to
  macOS, which then shows the avatar in the app icon's place. That needs an entitlement and a
  provisioning profile Akari's build doesn't have, so the avatar is the banner's attachment.*
- *The client's own sound is a Discord asset; Akari plays the system's.*
- *A DM named in the text reads "@" and the recipient's display name; the client prefers a friend
  nickname, which Akari's store doesn't keep.*

### A system message's banner

The client's notification text for it (`SystemMessageUtils.stringify`, module 779014, en-US),
which often isn't the message list's line ([message-list.md](message-list.md#system-messages)):
no "See all …" or "Edit Group" links, a server named where the list doesn't.

| Kind | Banner |
|---|---|
| Someone added, removed, left (a group DM and a thread alike) | "Ray added Mira to the group.", "Ray removed Mira from the group.", "Ray left the group."; none without the other person |
| A call | "Ray started a call."; none while the reader is in it, or without the call |
| A rename | "Ray changed the channel name: Fun" (a group DM too), "… the thread name: …", "… the post title: …" |
| A group's icon | "Ray changed the group icon." |
| A pin | "Ray pinned a message to this channel." |
| A join | The list's welcome, the same thirteen by the message's time; a bot's "Bot was added to the server." or "Ray has added Bot to the server." |
| A boost, at any level | "Ray just boosted the server!", without the count or the level |
| The invite reminder | "Wondering who to invite? Start by inviting anyone who can help you build the server!" |
| A thread's starter message | `Ray started a thread, "plans"`, the thread's name |
| A shared Nitro trial | "Ray shared a Nitro trial with you!" (module 411238) |
| A role subscription | "Ray joined Gold as a subscriber of Lab!", "Ray renewed Gold in their Lab subscription!", "… and has been a subscriber of Lab for 3 months!" |
| A purchase | "Ray has purchased Hat!"; none without the product |
| An app's premium | "Ray upgraded Bot to premium for this server! 🎉", "a deleted application" without it |
| An app added to or removed from a group DM | "Ray added the Bot app. See our help center for more info.", "… a deleted application. …" |
| An AutoMod notification | "Activity alerts are now enabled in Lab", "App interaction blocked in Lab", else "Unusual activity detected in Lab"; none without the server |
| Security actions | "Ray enabled security actions for Lab until 3:00 PM" (the hour and minute, in the Mac's format as every time), "Ray disabled security actions for Lab"; none without the server |
| Every other kind | Its content: a new thread's name as it was made, a stage's topic, … |

An empty text gives way as a person's message does (module 411238): the first embed's text,
else "Uploaded {name}", else the title alone. Only "none" posts nothing.

*Akari:*

- *The text isn't run through the notification parse: a mention or spoiler in a system
  message's content reads as typed. The fallbacks read the message as the list shows it (its
  embeds after Discord's filters, its attachments in their order).*
- *An AutoMod alert whose text is the flagged message (an embed the core keeps to itself) reads
  as the list's line, "AutoMod has blocked a message in #general". An AutoMod notification is
  told by its `notification_type` field.*
- *A server space's message reads as its content; the client words its music and leaderboard
  data, which Akari doesn't keep.*

## When

- Each notification the core keeps (`NotificationAdded`) posts once, in the core's order: within
  a batch the oldest first, and each post waits for the one before, so banners keep their order.
  Their avatars are asked for at once, so a burst's last banner doesn't wait for every avatar
  before it.
- **While Akari is in front too,** as a banner, with its sound and in the list (main 65260
  answers badge, banner, list and sound; Akari's notifications carry no badge number, the Dock's
  badge is set on its own). The channel open in the window doesn't notify while the window has
  focus: that is the core's rule.
- **Focus** is the main window being key with Akari active. A panel attached above it, such as
  the Threads browser, and a sheet on it, such as a link's confirmation or a Save panel, count as
  the window, as the client's modals are part of its page. The core hears every change, also the
  first before connecting, so Identify says "focused" or "unfocused"
  ([client-properties.md](../protocol/client-properties.md#fields)). *Akari:* switching the Mac
  to another user's session unfocuses Akari until the user is back; the client's focus is only
  its window's (module 531685).

## Twenty per channel, and taking back

- The core keeps twenty per channel: when a twenty-first comes, the oldest banner leaves
  Notification Center (module 534765).
- A channel opened, read on any device or focused again: its banners leave.
- At launch Akari removes every notification the last launch left, as the client does
  (module 119622).
- *Akari:* logging out, an expired session or Reconnect (a new session after the connection
  closed for good) takes back what the session posted. The client keeps nothing to take back at
  log out, and its banners outlive a reconnect; Akari's next session has no records to take
  them back by later.
- *Akari:* a notification taken back while its avatar loads or while the system adds it never
  shows, or is removed again at once.

## The click

- Brings the main window forward and opens the channel where it lives, not the message, as the
  client does (module 534765). Nothing is marked read by the click itself; the channel reads as
  any opened channel does.
- Another account's notification only brings the window forward, as does one clicked on the
  login screen.
- *Akari:* a voice or stage chat's notification opens the channel's server: the client opens the
  chat, which Akari doesn't have yet.
- A click on a banner left from before Akari quit launches it, and the channel opens once the
  last account's session is there: from the restored cache when the cache has it, else at READY,
  which fetches a thread or post Akari doesn't have first; the last place doesn't load
  meanwhile. The client opens such a banner through its `fallbackDeepLink` (modules 534765 and
  119622), a link to the channel at the message; *Akari:* the channel opens without the jump to
  the message, as for a banner of the running session. A kept click goes when the login screen
  shows instead.

## Permission

- Asked once, the first time a session is online, never at launch, and only while macOS hasn't
  asked yet: banners, sounds and the badge, so System Settings has Akari's badge switch. A
  notification that comes while the prompt is up waits for the answer.
- Read again before every banner, so a change in System Settings counts at the next one. Denied:
  nothing posts and one line is logged (subsystem `app.akari`, category `notifications`). Akari
  still sets the Dock's badge; whether it shows is macOS's own badge setting for Akari, which
  hasn't been checked with notifications denied.
- A prompt dismissed without an answer leaves macOS undecided: nothing posts and nothing is
  logged, as with desktop notifications off, and the session doesn't ask again. Allowed later in
  System Settings, the next banner shows; one that came while undecided never does.
- macOS's own settings for Akari (banner or alert, sounds, previews, Focus) apply on top.

*Akari:* an explicit request; the client asks for provisional authorization, which delivers
quietly to Notification Center until the user decides (module 119622), so it has no prompt to
dismiss and its notifications show there meanwhile.

## Preferences

The client's device settings, all on by default (module 803224), kept for every account on the
Mac (`AccountMemory.notificationPreferences`). There is no settings pane yet; macOS's own
settings for Akari turn the same things off.

- **Enable Desktop Notifications:** off, nothing posts. *Akari:* the client still plays its sound
  then (module 534765); Akari plays none. A notification that came while it was off never shows
  later, nor one whose body has no words: the client shows nothing late.
- **Sounds:** off, banners come silently.
- **Enable Unread Message Badge:** off, the Dock shows no dot; the number still shows.

## The Dock

- The core's app badge ([notifications.md](../protocol/notifications.md#the-app-badge)): its
  number when there is one, else "•" while a server shows unread and the unread badge is on,
  else nothing, as the client sets the Dock (module 253400).
- Read at the start, after READY or the restored cache, and on `AppBadgeChanged`; set only when
  the label changes. Logging out, an expired session or Reconnect clears it, as the client's
  unmount sets 0 (module 747310); the next session reads its own.
- No bounce: the client bounces the Dock only for an incoming call (module 747310).

## The window

As in the client on macOS (main 70527), the main window never closes. Its close button and ⌘W
leave full screen when the window is in full screen, else hide Akari as ⌘H does. ⌘Tab, the Dock
icon or a notification's click bring the window back as it was, and the session goes on
meanwhile: notifications, the Dock's badge and the cache. ⌘Q quits. While the window is
minimized, ⌘P and ⌥⇧⌘N do nothing: the client's shortcuts reach only a window that shows.
