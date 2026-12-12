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
client builds (read from its code, desktop 0.0.425 with web build 686755, module 613412), with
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
| `client_app_state` | `"focused"`. The client sends `"focused"` or `"unfocused"` by whether its window has focus and adds the key before each request; Akari's hosts don't report focus yet, so it is the state of a launch the user started |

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

`ClientBuild::current(os)` holds the defaults, last refreshed on 2026-12-11 from Discord
0.0.425 for macOS:

| Value | Default | Where it came from |
|---|---|---|
| `client_build_number` | 686755 | The web build 0.0.425 loaded on 2026-12-07; the client inlines it in its code |
| `client_version` (macOS) | 0.0.425 | `CFBundleVersion` of `Discord.app` |
| `client_version` (Linux) | 1.0.161 | Not refreshed: 0.0.425 is the macOS app. The update endpoint said 1.0.174 on 2026-12-11 |
| Electron | 44.11.5 | `CFBundleVersion` of `Electron Framework.framework/Resources/Info.plist` in that app |
| Chrome | 152.0.7977.169 | The `Chrome/` version in that framework's binary |

Discord moves on weekly: on 2026-12-11 the macOS installer was already 0.0.427 and
`discord.com/app` named build 693686. The Linux values mix releases: its host version is
from October, its Electron is the macOS app's, assumed to be the same (**unverified**: its
archive is a tar.gz without an index, so the version can't be read without downloading all
of it). That is acceptable while only `akari-cli` runs on Linux; the Linux app needs a
Linux refresh first.

## Refreshing them

Refresh when Discord ships a new desktop host or Electron version, or every few weeks;
an old build number makes experiment-gated features disappear. Take the macOS values from one
release, update `ClientBuild::current`, its test and the table above:

```sh
curl -s https://discord.com/app | grep -o 'BUILD_NUMBER":"[0-9]*'
# The macOS app: follow the installer's redirect, which names the version, and open the DMG.
curl -sI 'https://discord.com/api/downloads/distributions/app/installers/latest?channel=stable&platform=osx&arch=arm64' | grep -i '^location'
curl -s 'https://discord.com/api/updates/stable?platform=linux'
# Electron: CFBundleVersion in Discord.app/Contents/Frameworks/Electron Framework.framework/Resources/Info.plist,
# then its Chrome version:
curl -s https://releases.electronjs.org/releases.json | jq -r '.[] | select(.version=="<electron>") | .chrome'
```

`https://discord.com/api/updates/stable?platform=osx` is the old updater's endpoint; it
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
