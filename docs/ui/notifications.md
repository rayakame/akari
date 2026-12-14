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
  [notifications.md](../protocol/notifications.md#title-and-body)). A system message reads as its
  line in the message list ([message-list.md](message-list.md#system-messages)); one the list
  words nothing for posts nothing, and a call's line is the client's plain text ("Mira started a
  call."), with no words, so no banner, while the reader is in the call (module 779014).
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

## When

- Each notification the core keeps (`NotificationAdded`) posts once, in the core's order: within
  a batch the oldest first, and each post waits for the one before, so banners keep their order.
- **While Akari is in front too,** as a banner, with its sound and in the list (main 65260
  answers badge, banner, list and sound; Akari's notifications carry no badge number, the Dock's
  badge is set on its own). The channel open in the window doesn't notify while the window has
  focus: that is the core's rule.
- **Focus** is the main window being key (an attached panel such as the Threads browser counts)
  with Akari active. The core hears every change, also the first before connecting, so Identify
  says "focused" or "unfocused" ([client-properties.md](../protocol/client-properties.md#fields)).

## Twenty per channel, and taking back

- The core keeps twenty per channel: when a twenty-first comes, the oldest banner leaves
  Notification Center (module 534765).
- A channel opened, read on any device or focused again: its banners leave.
- At launch Akari removes every notification the last launch left, as the client does
  (module 119622).
- *Akari:* logging out or an expired session takes back what the session posted; the client keeps
  nothing to take back. A reconnect, a new session of the same account, leaves them.
- *Akari:* a notification taken back while its avatar loads or while the system adds it never
  shows, or is removed again at once.

## The click

- Brings the main window forward, opening it again if it was closed, and opens the channel where
  it lives, not the message, as the client does (module 534765). Nothing is marked read by the
  click itself; the channel reads as any opened channel does.
- Another account's notification only brings the window forward, as does one clicked on the
  login screen.
- *Akari:* a voice or stage chat's notification opens the channel's server: the client opens the
  chat, which Akari doesn't have yet.
- *Akari:* a click on a banner left from before Akari quit launches it, and the channel opens once
  the last account's session is there (not observed in the client).

## Permission

- Asked once, the first time a session is online, never at launch, and only while macOS hasn't
  asked yet: banners, sounds and the badge (System Settings' badge switch also governs the
  Dock's).
- Read again before every banner, so a change in System Settings counts at the next one. Denied:
  nothing posts and one line is logged (subsystem `app.akari`, category `notifications`); the
  Dock's badge still shows.
- macOS's own settings for Akari (banner or alert, sounds, previews, Focus) apply on top.

*Akari:* an explicit request; the client asks for provisional authorization, which delivers
quietly to Notification Center until the user decides (module 119622).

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
  the label changes. Logging out or an expired session clears it, as the client's unmount sets 0
  (module 747310).
- No bounce: the client bounces the Dock only for an incoming call (module 747310).

## Closing the window

*Akari:* closing the main window (its close button, ⌘W) doesn't quit Akari. The session goes on
without it: notifications, the Dock's badge and the cache. The Dock icon or a notification's
click opens the same window again, as it was. ⌘Q quits. The client on macOS hides the whole app
instead, after leaving full screen (main 70527), which ⌘Tab also undoes; Akari's window closes
as other Mac apps' windows do, so ⌘Tab brings no window back until the Dock icon is clicked.
