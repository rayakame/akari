# Protocol notes

Notes on the Discord user-account API as Akari uses it: the gateway (connecting,
identify and resume, zstd-stream compression, opcodes, events), REST (endpoints, rate
limits, error codes), data models, and observed behavior the reference doesn't cover.

The main reference is [Discord Userdoccers](https://docs.discord.food). These notes
don't copy it. They record what Akari relies on, the decisions we made, and the gaps or
surprises we found.

## Files

- [client-properties.md](client-properties.md): the client identity Akari sends and how to refresh it
- [gateway.md](gateway.md): connecting, zstd-stream, heartbeats, identify, resume, close
  codes, limits, presence, guild subscriptions
- [login.md](login.md): email/password and QR code login, logout, token storage
- [ready.md](ready.md): READY, gateway capabilities, gateway guilds
- [dispatches.md](dispatches.md): the dispatches after READY, partial updates, and what the
  state store does with each
- [models.md](models.md): users, guilds, channels and messages, and how they map to Rust
- [messages.md](messages.md): loading history, refreshing after a new session, sending with
  a nonce, request errors
- [reactions.md](reactions.md): adding and removing reactions and listing who reacted: the
  routes, the emoji in the path, the optimistic change and its undo, the errors
- [emoji-picker.md](emoji-picker.md): what the core gives the emoji picker: Unicode's emoji and
  their names, the user's servers' emoji and which may be used where, the recently used
  reactions, the quick reactions, search
- [rate-limits.md](rate-limits.md): per-route and global REST limits and how Akari stays
  within them
- [user-settings.md](user-settings.md): the settings proto (server folders and order, the
  display settings, the status and quiet mode) and the user guild settings (mutes,
  notification levels, suppress settings), and opt-in channels
- [read-states.md](read-states.md): read states, the unread rule, mention counting and the
  badges on channels, servers, folders and DMs
- [notifications.md](notifications.md): which messages notify and in which words, the records
  and their events, window focus, a resume's replay, the app badge, and the inbox's recent
  mentions
- [cache.md](cache.md): the SQLite disk cache per account, the cold start from it, and when
  it's written and deleted
- [cdn.md](cdn.md): images from Discord's CDN and media proxy: URLs, sizes and forms, signed
  links and their renewal, downloads without the token, the images kept on disk

## Conventions

- One file per topic, e.g. `gateway.md`, `rate-limits.md`, `read-states.md`.
- Link the relevant docs.discord.food page for every claim, or say how it was observed.
- Mark anything not yet confirmed against real traffic as **unverified**.
- Never include tokens, cookies, real user/guild/channel IDs, message content or other
  personal data. Use obviously fake values in examples.
