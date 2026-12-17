# UI reference

Reference notes on how the official Discord client looks and behaves, so every Akari
app can mirror it and Discord users can switch with zero relearning.

## What goes here

- Layout: server rail, channel list, message area, member list, user panel, and how
  they resize, collapse and scroll
- Interaction patterns: unread and mention indicators, replies, threads, reactions,
  embeds, attachments, typing indicators, jump to unread, message grouping by author
  and time, hover actions, context menus
- Keyboard shortcuts and their per-platform mapping (Cmd on macOS, Ctrl elsewhere)
- Theme colors for the dark and light themes
- Places where a platform convention wins over Discord's behavior, and why

## Files

- [layout.md](layout.md): how the window is divided, the size of each part, and the connection
  bar
- [server-list.md](server-list.md): the server rail, its order, icons, pill and initials
- [channel-list.md](channel-list.md): categories, channel rows, and the DM list at home
- [thread-browser.md](thread-browser.md): a channel's threads: the header's Threads popout, the
  "See all threads" modal, their sections, search and older threads, and "More Active Threads"
- [thread-create.md](thread-create.md): creating a thread: where it starts, the New Thread form,
  the default name, refusals and closing
- [forum.md](forum.md): a forum's page: its frozen list and the pill, search, the tag filter,
  Sort & View, list and gallery cards with NEW and "(N New)", older posts, a post beside the
  forum with its beginning and bar, the form for a new post, media channels, and the row's
  counts
- [cursors.md](cursors.md): which cursor shows where, and the one authority for each region
- [message-list.md](message-list.md): message layout, the grouping rule, times, day dividers,
  system messages, loading history, the channel's start, jump to present, edits and deletes
- [replies.md](replies.md): starting a reply, the reply bar and its switch, the line over a
  reply in its states, the spine, the jump to the answered message and the way back, Escape
- [reactions.md](reactions.md): the pills under a message, a click on one, the count's roll,
  a pill's tooltip, quick reactions, the reactions window, removing reactions, "Show emoji
  reactions", and a forum post's reactions
- [emoji-picker.md](emoji-picker.md): the emoji picker for reacting: what opens it and where it
  stands, the field, the strip, the grid and the footer, the sections, search, the keys and the
  pointer, and what is left out
- [edit-delete.md](edit-delete.md): editing a message in its row (the editor, its keys, a
  save and a refusal), "(edited)" in its three places, and deleting with its question
- [pins.md](pins.md): pinned messages: the header's button and its dot, the popout with its
  cards, Jump and ✕, paging and the empty state, ⌘P and a pin line's link, pinning and unpinning
  with their questions and Discord's alerts
- [inbox.md](inbox.md): the title bar's Inbox button, ⌘I, and the inbox popout's Mentions tab:
  the filter menu, the cards with their channel, Jump and ✓, paging and the empty state
- [message-actions.md](message-actions.md): what the user may do with a message: reply, edit,
  delete, pin, react, mark unread, copy its link, create or view its thread, and by which rule;
  the hover bar (size, place, buttons in order, with Shift), the message menu's groups, Mark
  Unread and Option-click
- [markdown.md](markdown.md): message formatting: Discord's markdown, mentions and tokens, and
  the cases still to observe
- [images.md](images.md): avatars, icons and the other pictures: sizes per place, sharpness,
  animation, memory
- [emoji.md](emoji.md): custom emoji in the text (the box, jumbo, the name, animation, failure)
  and stickers under it (the row, formats, animation, Lottie, failure)
- [attachments.md](attachments.md): a message's files: the mosaic, loading and failure, GIFs
  and videos, file rows, alt text, spoilers, sensitive media and the age gate
- [embeds.md](embeds.md): link previews and bots' cards: which show, media alone or a card, the
  card's rows, GIFVs and videos, the link text hidden, covers
- [viewer.md](viewer.md): the media viewer: what opens it, its layout, the media's size, zoom
  and pan, keys, videos, actions, motion and loading
- [theme.md](theme.md): the dark and light color tokens
- [typography.md](typography.md): the type scale, every text style's size and weight, and how
  they were matched to the official client
- [composer.md](composer.md): the composer, sending, failed messages, slowmode and the length
  limit
- [notifications.md](notifications.md): banners (title, body, avatar, sound, grouping), when they
  show, taking them back, the click, permission, the device preferences, the Dock's badge, and
  the window that closes without quitting
- [shortcuts.md](shortcuts.md): keyboard shortcuts and which ones Akari has
- [login.md](login.md): the login screen

## Conventions

- One file per topic, e.g. `layout.md`, `shortcuts.md`, `message-list.md`.
- Describe behavior in our own words, tables or our own diagrams.
- Never check in Discord assets: no screenshots, logos, icons, illustrations, sounds or
  the gg sans font. Akari uses platform icons (SF Symbols, Adwaita, Material) and
  system fonts.
