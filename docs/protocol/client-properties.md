# Client properties

The "super properties" describe the client. Akari sends the same object as `properties`
in gateway Identify (with Identify's own keys after it) and, base64-encoded, as the
`X-Super-Properties` header on every REST request. `akari_core::properties::ClientProperties` builds it.

Source: [Client Properties](https://docs.discord.food/reference#client-properties). The
reference says no field is strictly required. It calls the header "highly recommended due
to its significance in anti-abuse systems", and says experimental features need a recent
`client_build_number`.

## Which client Akari claims to be

Akari presents itself as the **official desktop client** of the host OS: `browser:
"Discord Client"`, `release_channel: "stable"`, the desktop host version and the Electron
User-Agent. A different identity, such as a browser name of "Akari", would stand out to
anti-abuse systems and draw captchas. Decided on 2026-10-07.

`browser_user_agent` is also the `User-Agent` header of every HTTP request and WebSocket
upgrade. The reference says the two must match, and building both from one field means
they can't drift apart.

## Fields

`ClientProperties::desktop(&HostInfo, &ClientBuild)` builds the object the official desktop
client builds (read from its code, desktop 0.0.427 with web build 693686, module 613412), with
the keys in its order:

| Field | Value |
|---|---|
| `os` | `Mac OS X` or `Linux` |
| `browser` | `Discord Client` |
| `release_channel` | `stable` |
| `client_version` | Desktop host version (`ClientBuild::client_version`) |
| `os_version` | What Electron's `process.getSystemVersion()` returns: on macOS the macOS version with three numbers (`26.1.0`; a missing number counts as 0), on Linux the kernel release (`uname -r`) |
| `os_version_is_release` | `true`, except on a Mac whose version is unknown: then `os_version` is empty and this is `false`, as in the client |
| `os_sdk_version` | macOS only: the Darwin major version, the kernel release's first number |
| `os_arch`, `app_arch` | `arm64` or `x64` |
| `system_locale` | BCP 47 tag; also the `X-Discord-Locale` header |
| `has_client_mods` | `false` |
| `browser_user_agent` | `Mozilla/5.0 (<platform>) AppleWebKit/537.36 (KHTML, like Gecko) discord/<client_version> Chrome/<chrome> Electron/<electron> Safari/537.36` |
| `browser_version` | Electron version |
| `client_build_number` | Web build number |
| `native_build_number` | Left out. The client sets it only to the new desktop updater's metadata version, which the stable macOS distribution leaves `null`; without one the key is missing, not `null` |
| `client_event_source` | `null` (the client sends `"OVERLAY"` only from its game overlay) |
| `client_app_state` | `"focused"` or `"unfocused"`, by whether the main window has focus, as the client sends it with each request (module 183636). The properties hold the state at launch, `"focused"` for a launch the user started; `Account::set_window_focused` reports each change, every later request carries the new state and so does the next Identify. Both header values are built once with the REST client, and a change only swaps which one goes out |

`<platform>` is `Macintosh; Intel Mac OS X 10_15_7` on macOS, as in every Chromium on a
Mac, and `X11; Linux x86_64` or `X11; Linux aarch64` on Linux.

The host reports both versions in `HostInfo`: `os_version` (on macOS
`ProcessInfo.operatingSystemVersion`, in `akari-cli` `sw_vers -productVersion`) and
`kernel_release`. Before December 2026 Akari sent the kernel release as `os_version` on macOS
too.

Not sent (decision, effect on anti-abuse **unverified**): the per-launch UUID
`client_launch_id`, `launch_signature` and `client_heartbeat_session_id`; the
`X-Installation-ID` header (see `installation_id` in [gateway.md](gateway.md#identify)); and
the Linux-only `window_manager`, `distro`, `runtime_environment` and `display_server`.
`install_source` doesn't come from the desktop client either.

Identify sends this object with two more keys after it; see
[gateway.md](gateway.md#identify).

## Current values

`ClientBuild::current(os)` holds the defaults, last refreshed on 2026-12-12 from Discord
0.0.427 for macOS:

| Value | Default | Where it came from |
|---|---|---|
| `client_build_number` | 693686 | `BUILD_NUMBER` in the HTML of `https://discord.com/app` on 2026-12-12; the client inlines the same number in its code |
| `client_version` (macOS) | 0.0.427 | `CFBundleVersion` of the host's `Discord.app` |
| `client_version` (Linux) | 1.0.161 | Not refreshed: 0.0.427 is the macOS app. The update endpoint said 1.0.174 on 2026-12-11 |
| Electron | 44.12.1 | `CFBundleVersion` of `Electron Framework.framework/Resources/Info.plist` in that app |
| Chrome | 152.0.7977.169 | The `Chrome/` version in that framework's binary |

A scheduled workflow (`.github/workflows/discord-build.yml`) compares the build number with
the one on `discord.com/app` every Monday and opens an issue when they differ.

The Linux values mix releases: its host version is from October, its Electron is the macOS
app's, assumed to be the same (**unverified**: its archive is a tar.gz without an index, so
the version can't be read without downloading all of it). That is acceptable while only
`akari-cli` runs on Linux; the Linux app needs a Linux refresh first.

## Refreshing them

Refresh when Discord ships a new desktop host or Electron version, or when the workflow's
issue says the build moved; an old build number makes experiment-gated features disappear.
Take the macOS values from one release, update `ClientBuild::current`, its test and the table
above:

```sh
curl -s https://discord.com/app | grep -o 'BUILD_NUMBER":"[0-9]*'
# The macOS host: the distribution manifest names its version and its package, a
# brotli-compressed tar with files/Discord.app inside.
curl -s 'https://updates.discord.com/distributions/app/manifests/latest?channel=stable&platform=osx&arch=arm64' | jq '.full'
curl -s 'https://discord.com/api/updates/stable?platform=linux'
# Electron: CFBundleVersion in Discord.app/Contents/Frameworks/Electron Framework.framework/Resources/Info.plist,
# then its Chrome version:
curl -s https://releases.electronjs.org/releases.json | jq -r '.[] | select(.version=="<electron>") | .chrome'
```

Since 0.0.427 the installer DMG (`/api/downloads/distributions/app/installers/latest`) holds
a small launcher that fetches the host, so its `Discord.app` has no Electron framework to
read. `https://discord.com/api/updates/stable?platform=osx` is the old updater's endpoint; it
still said 0.0.421 on 2026-12-11 and no longer follows the macOS releases.

## Overriding at runtime

A host app can change any value without a new Akari release, for example from remote
configuration. It can pass its own `ClientBuild` to `ClientProperties::desktop`, or edit
the public fields of the result before creating the `DiscordClient`. The `DiscordClient`
then sends those values everywhere: in Identify, `X-Super-Properties`, `User-Agent` and
`X-Discord-Locale`.

## Mobile clients (later)

`ClientProperties` only models the desktop client (`DesktopOs`). The iOS and Android apps
will need their own identity when they come: the properties of the official mobile
clients (`os: "iOS"` / `"Android"`, their `browser`, `client_version`, device fields) and
the HTTP headers those clients send. Presenting a mobile app as a desktop client would
stand out to the same anti-abuse systems this identity exists for.
