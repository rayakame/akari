# Cursors

Which cursor the pointer shows where, and what decides it. Each region has one authority, or
leaves the cursor to AppKit; none sets a cursor over another's region. Audited 2026-10-23 after
Chris's tests of #29, where views behind a popout and neighbouring message rows fought over it.
Anything clickable shows the pointing hand (Chris, 2026-10-23).

`CursorArea` sets its cursor from its own tracking (active in the active app, key window or not:
cursor rects only work in a key window and went stale in a panel that took the key before its
content was laid out). Leaving one, the pointer shows what lies there now: another area's
cursor, the message list's choice, the I-beam over editable text, else the arrow, whichever
tracking event comes first.

| Region | Cursor | Authority |
|---|---|---|
| The message list (each of the channel's and the split's): rows, a message's text, links, mentions, hidden spoilers and code blocks, thread boxes, a reply's line (its text and its spine), Retry and Delete, Try again, the hover bar; the bars over it (unread, jump, locked, status) | I-beam over text, pointing hand over what clicks (the hover bar's buttons, the arrow on the bar beside them; a reaction and the add button after them, the not-allowed sign over a reaction that only shows; custom and Unicode emoji, stickers, images and videos and a spoiler's cover, a sensitive cover's eye, ALT buttons, Download on files and videos, a file's name, an embed's links, images, video pill and covered card, the unread bar, the jump bar's button too), arrow elsewhere (also over media waiting for a scan or under a sensitive cover) | The list's tracking area (`MessageTableController`): it hit-tests on every move, scroll, update and key change, while its window is key and on top at the pointer; over a bar it takes the bar's `CursorArea`. Text views and boxes track nothing themselves. |
| The composer | I-beam | AppKit (NSTextView's own) |
| A message's editor in its row: the text, "cancel" and "save" | I-beam over the text, pointing hand over the links | The message list's authority |
| The delete, pin and unpin questions (key): Cancel and the yes | Pointing hand | Each button's own tracking area; the message in its box takes no pointer |
| The reply bar over the composer's text: the band, its switch and ✕ | Pointing hand | `CursorArea` |
| The channel header: the "# parent ›" link, the Threads button, the pins button (the arrow while it is disabled), the thread's "…" | Pointing hand | `CursorArea` |
| The split's header: its title, "…", the X | Pointing hand | `CursorArea` |
| The split's gap and the sidebar's edge | Resize left and right, held through a drag | `ResizeCursor`: one push on hover or a drag's start, one pop at the end or when the view goes |
| The Threads browser's panel (key): cards, the modal's X, the field's clear button | Pointing hand | `CursorArea` |
| The pins popout (key): a card's Jump and ✕ (the arrow while the ✕ is busy), Load more, Try Again; the arrow over the cards' messages, which take no pointer | Pointing hand | `CursorArea` |
| The browser's search field | I-beam | AppKit (the field is AppKit's own, in the key panel) |
| The browser's Create and the empty state's Create Thread | Pointing hand | `CursorArea` |
| The New Thread form: the X, the private checkbox and its label | Pointing hand (the arrow over the disabled checkbox) | `CursorArea` |
| The form's name field and composer | I-beam | AppKit (an NSTextField and the composer's NSTextView) |
| The form's source message | I-beam over its text, pointing hand over a link, arrow elsewhere | Its own tracking area (`MessagePreviewView`), as the list decides for a message |
| A floating split's card over the channel's list | What lies there | The list asks `CursorArea.cursor(at:in:)` for what isn't its own: an area, another authority, the I-beam over editable text, else the arrow |
| The shield under the browser | Arrow | Its own tracking area (`ShieldWindow`) |
| More Active Threads (never key): its rows and "See All" | Pointing hand | `CursorArea` |
| The forum page: cards (list and gallery, edge to edge), Sort & View, tag pills, All and Select Tags' pills and Clear all, the guidelines button and its Close and View All, the status row's Clear, the New Posts pill, New Post and Post (the arrow while they're off), the form's × and tag pills (the arrow over a pill that can't be chosen), the empty state's Create a post | Pointing hand (the arrow over Clear all with no tag chosen) | `CursorArea` |
| The forum's search field, the form's title and message | I-beam | AppKit (the fields' own) |
| A post's bar: Follow or Following (the arrow on an archived post's), Copy Link | Pointing hand | The message list's authority (they're its buttons) |
| A thread's starter row: Jump, while the pointer is on the row | Pointing hand | The message list's authority (it's its button) |
| The media viewer (key): zoomable media; its buttons, arrows and strip; a video; the scrim | Zoom in or zoom out (the arrow before macOS 15); pointing hand; the player's own; arrow | The viewer's tracking area (`ViewerView`): it hit-tests on every move and zoom |
| An emoji's or sticker's popout (key): a server row that opens, "Show More" | Pointing hand | `CursorArea` |
| The hover card over an emoji or sticker | None of its own: it takes no mouse events | The list keeps deciding under it |
| Everything else: the server rail, the channel and DM lists, the user panel, the title bar, menus, alerts, the login screen (its fields: AppKit's I-beam) | Arrow | AppKit's default |

Discord also shows the pointer over the channel and DM rows and the server icons; Akari's show the
arrow there, as macOS lists do.
