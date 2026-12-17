# Inbox

The title bar's Inbox button, ⌘I, and the inbox popout with its Mentions tab: the user's recent
mentions, a filter menu, each mention in a card with its channel, Jump and ✓. Read from the
official client's code and stylesheets (0.0.427: the inbox module 713024, the recent mentions
store 849171 and its actions 378939, the title bar 747310); nothing here was observed in a
running client. English words are the en-US bundle's. Sizes are at 100 % zoom and default
density, colors by their token in [theme.md](theme.md). What the core keeps, the requests and
the live rule are in [notifications.md](../protocol/notifications.md#recent-mentions).

The official inbox has five tabs: Unreads (its default), Mentions, Bookmarks, Reminders and
Scheduled, and remembers the last one in the user's settings. Akari's inbox has Mentions only
and always opens on it; the others come later.

## The title bar's button

- **Where:** in the title bar's trailing group, before the help button; Akari has no help
  button, so the Inbox button is last, 12 from the window's right edge, in the middle of the
  title bar's 32. A 24 box with corners of 6, the inbox icon at 18 in `icon-muted`; under the
  pointer the box takes `interactive-background-hover` and the icon `interactive-icon-hover`;
  while the popout is open the icon is `interactive-icon-active`. "Inbox" is its tooltip (below
  it) and VoiceOver's name.
- The official button's badge is for an overdue reminder; Akari has no reminders.

*Akari: the SF Symbol `tray` at 15 in the 24 box, `textMuted`, `interactiveText` over
`hoverBackground` under the pointer and `interactiveTextActive` while open; no tooltip while the
popout is open, as the pins button.*

## Opening and closing

- A click on the button toggles the popout, and so does **⌘I** (Ctrl+I on Windows) from
  anywhere; the shortcut list calls it "Toggle inbox popout". While a modal or a layer is open,
  ⌘I does nothing: it neither opens the popout over it nor closes one under it.
- Escape and a click outside close it; so does Jump, unless Shift is held, and so does opening
  the New Thread form (module 747926). A notification's click leaves it open: the click only
  opens the channel behind it (module 534765).
- Each opening shows the list the core has and asks for the first page where the list needs
  one: on the first opening, after a new session, and after a filter change.

*Akari:*

- *View > Show Inbox (Hide Inbox while open) carries ⌘I. It is disabled while one of the
  session's modals is up (the questions, alerts, the reactions window, the Threads browser's
  modal, the media viewer) and does nothing under any other sheet or modal window and with the
  window in the Dock, as ⌘P ([pins.md](pins.md#opening-and-closing)).*
- *The popout is a key panel attached to the window over a clear shield, as the pins popout,
  and closes as it does. The inbox, the pins popout and the Threads popout take each other's
  place.*
- *The official ⌘⇧E (mark the top message read) belongs to the Unreads tab, which Akari doesn't
  have.*

## The popout

- **Frame:** 560 wide (the stylesheet allows 480 to 750), hanging 8 under the button (the
  popouts' default spacing) with its right edge on the button's; as tall as what it shows, at
  most 70 % of the window, 80 % in a window 800 high or less and 85 % in one 700 high or less.
  `surfaceHigh`, radius 8, a 1 `shadowBorder` ring and the panel's shadow.
- **Header:** 16 above and on the sides: the inbox icon at 20 in `icon-strong`, 8, "Inbox" at 20
  on a 24 line, semibold, in `interactive-text-active`, and at the right the filter button, a
  small secondary icon button with "Filter" as its tooltip. The official header also has "View
  Friend Requests", which Akari leaves out until it has a friends list.
- **Tabs:** 16 under the title row and across the whole width, each tab a fifth of it: its label
  at 14 semibold on a 20 line, 8 on its sides and 16 under it; the selected tab's label in
  `text-brand` over a 2 line of the same color with rounded top corners. Akari's one tab,
  "Mentions", is as wide as one of the five, at the left. *Akari: a 1 `borderSubtle` line under
  the tabs (the stylesheet gives the bar a border color; its rule wasn't read).*

### The filter

The filter button's menu has three checkable items:

| Item | Checked | Off |
|---|---|---|
| Include @everyone mentions | @everyone and @here count | they don't |
| Include @role mentions | the user's roles count | they don't |
| Include all servers | every server's, DMs' and groups' mentions | only the open server's |

- "Include all servers" is in the menu only while a server's channel is open.
- The choice stays on the device for every account (the official client's local storage),
  all three on by default. Each change asks for the first page again.
- With "Include all servers" off, the list follows the open server: another server asks for its
  first page, and at Home the filter turns into all servers, which stays.

### The list

- **The cards:** 16 from the popout's top and sides, the newest mention first, 16 apart. Each
  card (`surfaceHigher`, a 1 `borderSubtle` border, radius 8) has its channel's header, then the
  message 12 under it and 12 above the card's bottom, as the list draws it, without the avatar's
  animation; the official client draws it compact where the user chose the compact layout.
- **The channel's header:** the server's icon at 30 with the server's name as its tooltip (a DM:
  the person's avatar; a group: its icon; both at 32), the channel's symbol and name (16
  semibold on a 20 line, `textDefault`; a DM or a group without the symbol), and under it at 12
  on a 16 line: "Server › category" for a channel in a category, the server's name for one
  without, "Server › parent" for a thread or a post, "N Members" for a group ("1 Member", "No
  Members"), and the person's activity for a DM. A click on the header jumps as Jump does.
- **Jump and ✓** stand at the header's right, always shown: small secondary icon buttons,
  "Jump to Message" and "Mark As Read" (their tooltips and VoiceOver names).
- **Jump** goes to the message in its channel, opening the channel where it lives and loading
  around the message, which flashes; the popout closes unless **Shift** is held, and then the list
  jumps behind it. Nothing is marked read.
- **✓** removes the mention from the inbox: the card goes at once, and Discord forgets the
  mention, on the user's other devices too. Despite the tooltip, nothing is marked read: the
  channel's unread state and badges stay. A refusal brings nothing back.
- **Paging:** 25 a page. Within 250 of the list's end the next page loads, a spinner with 48
  around it in place of the last card's 16; while Discord has more, "Load more messages" (a
  full-width small secondary button, 16 under it) asks for it too.
- **First page:** a spinner with 48 around it.
- **Empty:** in a column at least 360 high, centered, 16 on its sides: the @ at 36 in a circle
  of `background-base-low` 22 around it, in `text-muted`; 16; "You made it through everything!"
  at 24 on a 32 line, semibold, in `text-strong`; 8; "Protip:" at 14 medium in
  `text-feedback-positive` and "Whenever someone mentions you it will be saved here for 7 days."
  at 12 on a 16 line in `text-default`.
- **Behind the age gate:** a mention in a channel the user hasn't agreed to see shows its text
  alone, without its attachments, embeds, stickers and reactions. A mention in a channel the
  user may not see at all, or one Discord's answer names but the client doesn't know, has no
  card.

*Akari:*

- *The header's stylesheet isn't in the copy: it is 12 under the card's top, 16 from its left
  and 12 from its right, a 36 row with the icon and the name 8 apart; a server's icon has
  corners of 8 (the icon's own stylesheet rounds it fully, which the header's may change), an
  avatar is round; the name's symbol is the channel list's SF Symbol at 11. The official header
  also has a chevron, from the Unreads tab's collapsing sections, which the Mentions tab never
  collapses; Akari leaves it out. A DM shows no activity: Akari has no presence yet. A group
  without an icon shows the group symbol on a disc, as in the DM list: Discord's default is its
  own asset.*
- *Jump and ✓ are the SF Symbols `arrow.right.circle` and `checkmark` in the pins card's 32
  square buttons, 8 apart.*
- *Jump on a mention in a voice or stage channel's chat opens its server, as a notification's
  click does: Akari doesn't open those chats yet. The official client opens the chat.*
- *Jump and a click on the header go straight to a likely spammer's message: Akari marks likely
  spammers nowhere yet, the message list included. The official client asks first in a DM or for
  a user who may time members out, and otherwise refuses ("This person is likely a spammer").
  Blocked and ignored authors' mentions, which it refuses too, have no card.*
- *A page that failed with no card to show says "Akari couldn't load your mentions." with "Try
  Again" in the empty state's place, which asks for that page again: the first, or the next one
  once every card went; the official client keeps its spinner. Where cards show (an earlier
  session's, or a first page that failed after a wider filter), the sentence and "Try Again"
  stand under the last card; while Discord has more, "Load more messages" stands there instead,
  says nothing of the failure and asks for a first page. After a later page failed, "Load more
  messages" stays and asks again, and scrolling doesn't; nor does it after a page that brought no
  new card.*
- *Behind the age gate, a mention whose text is one link that its embed showed alone shows the
  link; the official client shows nothing under the header.*
- *The cards take no pointer but their header and buttons: links, spoilers, images and reactions
  open from the list, after Jump, as in the pins popout. The cards show no reactions. The
  official cards are as interactive as the list's and show the reactions.*
- *The next page also loads when the list's end is within 250 without a scroll, as when a short
  list ends in view, also once the ✓ took enough cards; the official client asks only as the list
  scrolls.*
- *The empty state has no stars beside the @'s circle: they are Discord's illustration.*
- *The cards a new session or a wider filter left stay until the next first page replaces them;
  the official client empties the list. Closing keeps the newest 25.*
- *No new first page when a card's attachment link is about to expire, as the official client
  asks on opening: Akari renews signed links itself.*
- *No arrow keys between cards and no Enter or Space to jump: Akari's rows have no keyboard focus
  yet. For VoiceOver, Jump to Message and Mark As Read are each card's actions.*
