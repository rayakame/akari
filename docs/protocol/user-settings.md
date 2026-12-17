# User settings

Two kinds of per-user settings come with READY: the settings proto (server order and
folders, among much else) and the user guild settings (mutes, notification levels,
suppress settings). The state store reads both and keeps them current from the gateway.
Akari writes one setting of them, the emoji picker's skin tone ([below](#the-skin-tone)).

## The settings proto

With the `USER_SETTINGS_PROTO` capability (bit 9, which Akari sends), READY has no
`user_settings`; `user_settings_proto` carries the settings as a base64
`PreloadedUserSettings` protobuf instead, and a missing field means "use the defaults"
([List of Capabilities](https://docs.discord.food/gateway/using-gateway#list-of-capabilities),
[Ready](https://docs.discord.food/gateway/gateway-events#ready)). The message is
`discord_protos.discord_users.v1.PreloadedUserSettings`
([Preloaded User Settings Object](https://docs.discord.food/resources/user-settings-proto#preloaded-user-settings-object));
the docs give the field order, and the field numbers come from the proto definitions they
link (discord-userdoccers/discord-protos, `PreloadedUserSettings.proto`).

Akari reads five fields with its own small reader (`gateway::settings_proto`, no protobuf
dependency) and skips everything else unread:

| Field | Number | Contents |
|---|---|---|
| `versions` | 1 | `Versions`: `data_version = 3` (uint32) |
| `guild_folders` | 14 | `GuildFolders`: `repeated GuildFolder folders = 1`, `repeated fixed64 guild_positions = 2` (deprecated, not read) |
| `text_and_images` | 6 | `TextAndImagesSettings` (below) |
| `notifications` | 7 | `NotificationSettings`: `BoolValue quiet_mode = 5`, `fixed64 focus_mode_expires_at_ms = 6` ([below](#status-and-quiet-mode)) |
| `status` | 11 | `StatusSettings`: `StringValue status = 1`, `fixed64 status_expires_at_ms = 4` |
| `GuildFolder` | | `repeated fixed64 guild_ids = 1` (packed or not), `Int64Value id = 2`, `StringValue name = 3`, `UInt64Value color = 4` |

A wrapper that is present but empty means 0 or "", an absent one `None`. Input that doesn't
decode (bad base64, a length past the end, a group, an unknown wire type, a name that
isn't UTF-8) is an error naming only a byte offset.

**The display settings** (`Store::display_settings`, `DisplaySettingsChanged`) come from
`text_and_images` (field numbers from the bundle's descriptors, checked by hand on
2026-10-24); wrappers are `BoolValue` unless said, and an absent field means Discord's default:

| Field | Number | Default | Values |
|---|---|---|---|
| `render_spoilers` | 4 | `ON_CLICK` (`StringValue`) | `ALWAYS`, `ON_CLICK`, `IF_MODERATOR` |
| `view_image_descriptions` | 7 | false | the ALT button on media with a description |
| `inline_attachment_media` | 9 | true | |
| `inline_embed_media` | 10 | true | |
| `gif_auto_play` | 11 | true | "Play GIFs when Discord is focused" |
| `render_embeds` | 12 | true | |
| `render_reactions` | 13 | true | "Show emoji reactions": off hides the reactions under messages, the quick reactions and Add Reaction; View Reactions, the remove items and a forum's cards and post bar stay ([reactions.md](../ui/reactions.md#show-emoji-reactions)). The number is from the public proto definitions, not checked against the bundle's descriptors |
| `animate_emoji` | 14 | true | |
| `animate_stickers` | 15 | 0 (`UInt32Value`) | 0 always, 1 on interaction, 2 never |
| `explicit_content_filter` | 19 | 1 (`UInt32Value`) | 0 disabled, 1 non-friends, 2 all |
| `explicit_content_settings` | 29 | — | `{guilds = 1, friend_dm = 2, non_friend_dm = 3}`, each 0 unset, 1 show, 2 blur, 3 block |
| gore (32), self-harm (35) | | — | the same shape as 29 |

A value Akari doesn't know (a new spoiler word, a sticker setting above 2) reads as the
default. A full `USER_SETTINGS_PROTO_UPDATE` without the field resets them to the defaults, a
partial one keeps them, and the disk cache keeps them for the next launch, as the folders.

### The skin tone

The emoji picker's skin tone ([emoji-picker.md](../ui/emoji-picker.md#the-skin-tone)) is
`text_and_images.diversity_surrogate`, field 1, a `StringValue` holding the modifier itself
(U+1F3FB to U+1F3FF, light to dark), `""` for the default (read from the official client's
descriptors and its settings manager, desktop 0.0.425). The official client moved it there from
its own storage (`EmojiDiversitySurrogate`) in a settings migration; every client of the account
reads the same tone.

- `Store::skin_tone` is the user's pick while its save is on its way, else Discord's value;
  `SkinToneChanged` says when it changes (a pick, a refusal, another device, a new session), apart
  from `DisplaySettingsChanged`, which re-reads every message. An absent, empty or unknown value
  is the default. A field 1 that appears twice is merged as protobuf merges a message: the later
  value replaces the earlier one, an empty later wrapper keeps it.
- **The write** is `PATCH /users/@me/settings-proto/1` with `{"settings": "<base64>"}` and nothing
  else (the official client adds `required_data_version` only when it replays an edit made
  offline). The proto holds only field 6: `text_and_images` as Discord last sent it in this
  session (READY, then each update that carried it), every field byte for byte, unknown ones
  too, every old field 1 left out, and field 1 first with the new tone. The default goes as a
  present but empty wrapper (`0a 00`), as the official client writes it; merged over an old
  value, that alone would keep the old one, which is why the old entries go. Sending the whole
  field works whether Discord merges it into what it has or replaces it.
- **When:** a pick is saved 10 s after it, later picks in that time joining it, as the official
  client saves it (`FREQUENT_USER_ACTION`, desktop 0.0.425). The field is read when the write
  goes, not at the pick, so a change another device made meanwhile goes along instead of being
  written over. One write at a time; a pick during a write waits its own 10 s. A pick equal to
  Discord's while nothing is on its way sends nothing. Before this session's READY (after a
  restore from the disk cache), and after a READY whose proto didn't decode, nothing is written
  over settings Akari hasn't read: the pick shows and waits. READY within the 10 s keeps their
  end; after them, READY starts 10 s of its own.
  A refusal (after the REST layer's own 429 waits) shows Discord's value again unless the user
  picked again meanwhile; the log names only the error's kind, never the token or the body. A
  2xx makes the sent tone Discord's value; the answer's settings aren't read: the gateway brings
  what others change.
- **Quitting** saves a pick still waiting at once (`Account::flush_settings`, beside the cache's
  flush and within its time limit), as the official client saves when its window goes. Closing
  an account drops it.
- The disk cache keeps Discord's tone (key `skin_tone`), never a pick on its way nor the bytes a
  write keeps.
- **Partial updates** replace each top-level field they carry, as the official client applies
  them (its merge drops the stored field and takes the update's, desktop 0.0.425), so a partial
  update with field 6 replaces what a later write sends.
- Not observed: whether Discord merges field 6 into what it has or replaces it (the official
  client sends the whole field, so both work), whether it echoes the update to the writing
  session, the route's rate limit, and the answer's shape (`{settings, out_of_date?}` in the
  client's code).

**The server list** (`Store::server_list`) follows the folders:

- An entry with an `id` is a folder: its available guilds in order, its name (`None` when
  empty: the app shows the guilds' names) and color (0xRRGGBB, `None` when unset). A folder
  whose guilds are all gone isn't listed.
- An entry without an `id` places its guilds, one by one, outside any folder
  ([Guild Folders Structure](https://docs.discord.food/resources/user-settings-proto#guild-folders-structure)).
- Guilds no entry places (joined since) come first, the newest join first: the official
  client shows a new server at the very top (observed 2026-10-14). Unknown and unavailable
  guilds are skipped, and a guild listed twice shows once.
- Without the field, the list is the join order, newest first.

`Store::guild_list` is the same list with each folder's guilds in its place. A change sends
`ServerListChanged`, also when a guild is joined, left or goes down.

- **Updates** come as `USER_SETTINGS_PROTO_UPDATE` with `{settings: {type, proto}, partial}`;
  type 1 is these preloaded settings, and `partial` means "merge with what you have"
  ([User Settings Proto Update](https://docs.discord.food/gateway/gateway-events#user-settings-proto-update)).
  Akari replaces the folders when the update carries field 14, keeps them when a partial
  one doesn't, and clears them when a full one doesn't; `text_and_images` (with the skin
  tone) the same way. Other types are ignored.
- **A proto that doesn't decode** changes nothing: READY keeps the folders and display
  settings the store had (from the last session or the disk cache), an update is skipped. Both
  log a warning with the byte offset, never the bytes.
- **Status and quiet mode** (fields 11 and 7) are read as [below](#status-and-quiet-mode).
- **Writes** (`PATCH /users/@me/settings-proto/1`) must send the whole top-level field they
  change, or its other subfields reset to their defaults
  ([Modify User Settings Proto](https://docs.discord.food/resources/user-settings-proto#modify-user-settings-proto)).
  Akari writes only the skin tone, with the whole of `text_and_images`
  ([The skin tone](#the-skin-tone)).

### Status and quiet mode

The status the user chose and quiet mode (Focus mode) live in the proto, so another device's
choice reaches Akari (field numbers from the official client's descriptors, desktop 0.0.427,
module 873298). Notifications read both
([notifications.md](notifications.md#status-and-quiet-mode)).

- `status.status` is `online`, `idle`, `dnd` or `invisible`; any other word, or none, reads as
  no status. `status_expires_at_ms` is its end, `0` for none. `quiet_mode` is on until
  `focus_mode_expires_at_ms`, `0` for no end. An end past the year 9999, which Akari's time
  can't hold, reads as no end too. A wrong wire type for either field makes the proto
  unreadable, as for the other fields.
- READY sets both. An update replaces each of the two it carries; a full update without one
  resets it (no status, quiet mode off), a partial one keeps it. A READY whose proto doesn't
  decode keeps both.
- `Store::status` is a status chosen with `Account::set_status` at once, until a READY or an
  update names another synced status than the one stored (a changed status or end); the first
  READY of a store only sets the baseline, so a status chosen before it outlasts it. Else the
  synced status until its end, else online, as the official client sets an expired status back
  (module 562518). `Store::quiet_mode` is on until its end.
- *Akari:* the ends are read when asked, when a message arrives; nothing waits for them, no event
  says the status changed, and nothing writes the expired status or quiet mode back to the
  settings, as the official client does at the end (module 562518).
- Neither is cached: READY brings both before any message.

## User guild settings

READY's `user_guild_settings` (`{entries, partial, version}` with
`VERSIONED_USER_GUILD_SETTINGS`, bit 3) has an entry per guild the user changed something
in (and for guilds the user has left), plus one with `guild_id: null` for DMs when the user
changed those ([User Guild Settings](https://docs.discord.food/resources/user-settings#user-guild-settings-object)).
`USER_GUILD_SETTINGS_UPDATE` replaces one entry. The store keeps each as `GuildSettings`
(`Store::guild_settings`), and a change sends `GuildSettingsChanged`:

- **Mutes:** a guild or a channel is muted while `muted` and its `mute_config.end_time` is
  unset or later than now (`muted_now`). Discord sends nothing when a timed mute runs out,
  so the account keeps one timer for the earliest end and sends `GuildSettingsChanged` for
  the guild then. It checks again after a reconnect, in case the computer slept past an end. `Store::channel_muted` is a channel's own override
  only: in the official client a muted category's channels look normal, and a muted server's
  icon isn't dimmed (observed 2026-10-14).
- **Levels:** `message_notifications` 0 all messages, 1 only mentions, 2 nothing, 3 inherit.
  `Store::notification_level`, the badges' level, walks the channel's override, its category's
  (a thread's: its channel's, then the category's), the guild's, then the guild's
  `default_message_notifications`. A guild without an entry has Discord's defaults. The
  notification rule's gate walks the official client's way, the channel's override, its direct
  parent's, the guild's, the default, so for a thread it skips the category; a thread's own
  level is its member's flags ([notifications.md](notifications.md#when-a-message-notifies)).
- **New forum posts:** a forum's or media channel's override flags `NEW_FORUM_THREADS_ON`
  (1 << 14) and `NEW_FORUM_THREADS_OFF` (1 << 13), on before off, say whether its new posts
  notify; without either, only where all messages notify
  ([notifications.md](notifications.md#new-forum-and-media-posts)). Not cached.
- **Unreads:** the `UNREADS_ALL_MESSAGES` and `UNREADS_ONLY_MENTIONS` flags (guild 1 << 11 and
  1 << 12, channel 1 << 10 and 1 << 9) become `unreads`.
- `suppress_everyone`, `suppress_roles` and `hide_muted_channels` are kept as sent. The
  suppress settings decide what counts toward a mention badge, not the highlighted row: the
  official client still tints a suppressed @everyone or role mention (observed 2026-10-14).
- **Category collapse isn't synced.** `channel_overrides[].collapsed` exists, but the
  official clients don't write it: collapsing or expanding a category in the web or the
  desktop client sends no request, and categories collapsed on the phone were expanded on
  the web (observed 2026-10-14). Akari ignores the field and keeps collapse in the app,
  per server. Don't add a sync for it.
- **How the official clients write levels** (observed 2026-10-14, for the follow-up that
  adds settings writes): the bulk route `PATCH /users/@me/guilds/settings` with only the
  changed field, e.g. `{"guilds":{"<guild>":{"channel_overrides":{"<channel>":{"message_notifications":0}}}}}`
  or `{"guilds":{"<guild>":{"message_notifications":1}}}`.

`notification_settings.flags` (`USE_NEW_NOTIFICATIONS` 1 << 4, `MENTION_ON_ALL_MESSAGES`
1 << 5) is kept from READY and NOTIFICATION_SETTINGS_UPDATE, without an event.

## Opt-in channels (community onboarding)

Servers with onboarding let members pick channels; the official client then shows only the
picked channels and the server's defaults, plus a "Show All Channels" switch. Akari's
`Store::channel_list` shows every channel the user can view, so on such servers it lists
more channels than the official client. The manual checks on large community servers will
show the difference.

Where the state lives:

- **The guild** has the `GUILD_ONBOARDING` feature (also `GUILD_ONBOARDING_EVER_ENABLED`,
  `GUILD_ONBOARDING_HAS_PROMPTS`); there is no flag bit for it
  ([Guild Features](https://docs.discord.food/resources/guild#guild-features)).
- **READY's `user_guild_settings`** (a `{entries, partial, version}` object with
  `VERSIONED_USER_GUILD_SETTINGS`, bit 3) has one entry per guild
  ([User Guild Settings Flags](https://docs.discord.food/resources/user-settings#user-guild-settings-flags),
  [Channel Override Flags](https://docs.discord.food/resources/user-settings#channel-override-flags)):
  - the entry's `flags`: `OPT_IN_CHANNELS_OFF` (1 << 13, show all channels) and
    `OPT_IN_CHANNELS_ON` (1 << 14, hide channels that aren't opted in);
  - `channel_overrides[].flags`: `OPT_IN_ENABLED` (1 << 12, the channel is shown), next to
    `FAVORITED` (1 << 11) and the unread settings.
- **The member's flags** say whether onboarding was started or completed
  (`STARTED_ONBOARDING` 1 << 3, `COMPLETED_ONBOARDING` 1 << 1;
  [Guild Member Flags](https://docs.discord.food/resources/guild#guild-member-flags)); the
  current user's member is in READY's `merged_members`.
- **The onboarding itself** (prompts, options with their `channel_ids`,
  `default_channel_ids`) is REST only: `GET /guilds/{guild.id}/onboarding`
  ([Get Guild Onboarding](https://docs.discord.food/resources/guild#get-guild-onboarding)).
  Picking options writes `OPT_IN_ENABLED` overrides, which arrive as
  `USER_GUILD_SETTINGS_UPDATE`
  ([User Guild Settings Update](https://docs.discord.food/gateway/gateway-events#user-guild-settings-update)).
- **Never listed:** channels with the flag `IS_GUILD_RESOURCE_CHANNEL` (1 << 7) or
  `IS_SCHEDULED_FOR_DELETION` (1 << 9)
  ([Channel Flags](https://docs.discord.food/resources/channel#channel-flags)). Akari
  doesn't filter these yet either.

The docs don't state the official client's rule. Its code (the mobile client's read state
store, read for facts on 2026-10-15) treats opt-in as on when the guild has the `COMMUNITY`
feature and the user's entry has `OPT_IN_CHANNELS_ON`, and a channel as picked when it or its
category has `OPT_IN_ENABLED`. Akari's badges follow its two rules there
([read-states.md](read-states.md#badges)): a channel whose newest message is over 7 days old
shows neither unread nor mentions, and a channel that isn't picked shows unread only with
mentions. Akari still lists every channel. **Unverified**, for the list: channels `@everyone`
can't view, the selected channel, favorites and channels with unread mentions show
regardless.
