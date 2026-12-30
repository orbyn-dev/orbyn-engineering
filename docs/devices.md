# Devices contract

What the web Device panel needs from the service: a list of Android AVDs and iOS simulators, and typed controls for them (toolbar
actions, touch, typing, fold, unfold, hinge). **Built; verified against a real iOS simulator (1 Dec 2026, [parity](parity.md) H26) and a real Android 15 / Pixel Fold emulator for foldable detection and hinge presets (5 Dec 2026)**: the web side is built and the service side (list, detail and typed actions, including the polled `frame` and the Android pointer and typing actions, the tools drawer and its one install, and the agent permission state and decisions) is built (see "As built"). The live screen, pointer/typing, `wm size`, and iOS frame capture have not run against a real `adb` or simulator. Eng 4 owns the service side. A name here changes only if the service
PR says so. Rows: H20-H25 and H31 in [parity](parity.md) (H22 is the tabs and float, H24 and H25 the fold and hinge controls, H31 tool versions).

Source: T3 Code at `9168ca73d` (MIT), ideas and field names only, no code copied. T3's contract is `packages/contracts/src/device.ts`
(`DeviceSummary`, `DeviceActionInput`), its fold client `apps/web/src/components/device/deviceFold.ts` and its hinge control
`packages/client-runtime/src/device/duoControl.ts`.

## Device

`GET /api/devices` answers `{devices: Device[], platforms: PlatformStatus[]}`. The list is rebuilt from the platform tools on each
call (short cache allowed, at most 2 s); the service never stores it.

| Field | Type | Notes |
| --- | --- | --- |
| `id` | string, max 256 | Stable per platform: AVD name for Android, or `android:<serial>` when the tool cannot read the AVD name; simulator UDID for iOS. Prefixed `android:` or `ios:` so ids never collide. |
| `name` | string | Display name, such as `Pixel 8` or `iPhone 17 Pro`. |
| `platform` | `android` or `ios` | |
| `state` | `booted`, `shutdown`, `booting`, `frozen` or `crashed` | T3 has `booted: boolean`; this contract names the state so a transition can be added later. The service also sends `booting` (iOS lists the simulator as `Booting`, or an Android emulator `adb` lists answers but `sys.boot_completed` is not `1`; no version, orientation or fold is read then) and `frozen` (an Android emulator `adb` lists that has not answered `sys.boot_completed` for 10 seconds, with `unresponsive_secs`; one answer clears it; iOS has no such signal). `crashed` (with `exit_code` and `ended_secs_ago`) is sent for an Android emulator this service started and that ended without a stop it asked for, for ten minutes (see Start and restart, Android); iOS never reports it. Every action and tool change still needs `booted`. |
| `version` | string | OS version, empty when unknown (T3 `version`). |
| `orientation` | `portrait`, `landscape_left`, `portrait_upside_down` or `landscape_right`, or absent | The current orientation, when the device is booted and the tool reports it (T3 `setOrientation`); absent when it is not booted or cannot be read. The web shows it when present and assumes none when absent. |
| `foldable` | boolean | See detection below. |
| `fold` | object or absent | Only when `foldable` and `state` is `booted`: `{posture, hinge_angle}`. |

`fold.posture` is `closed`, `half_opened`, `opened`, `flipped` or `tent` (T3's Android set; `flipped` and `tent` are read only).
`fold.hinge_angle` is a number in degrees or `null` when the tool does not report it. Booted devices with no readable posture have
`fold: {posture: null, hinge_angle: null}`.

`orientation` is read only and is the device's current orientation in this order: `portrait`, `landscape_left`, `portrait_upside_down`,
`landscape_right`. `rotate` sends the next value after it; with no reported orientation the web sends the first next one,
`landscape_left`, and shows none rather than inventing a start.

`PlatformStatus` is `{platform, available, code?, message?}`. `available: false` carries a code from the table below (T3
`DevicePlatformAvailability`). Physical devices, SSH hosts, Expo or Simlock pools are not in the beta: the list holds local AVDs and
simulators only.

When a booted emulator's AVD name cannot be read, that call lists booted devices by `android:<serial>` only: the shutdown AVD rows
are omitted, so the same running emulator is not drawn a second time as a shutdown row.

`GET /api/devices/{id}` answers the device's own fields **flat**, plus `actions`: `{id, name, platform, state, version, foldable, fold?, orientation?, actions: ActionType[]}`. The action types are what the device supports right now; the web reads `detail.id` and `detail.actions` at the top level and shows only what `actions` lists (T3: "the drawer only shows what the platform can do").

### Foldable detection

A device is `foldable` only when the service can prove it from the tool, never from the name.

- Android, booted: `adb -s <serial> shell cmd device_state print-states` names the supported states, and `print-state` gives the
  current one. At least one state must be a fold posture (`CLOSED`, `HALF_OPENED`, `OPENED`, `FLIPPED` or `TENT`); the current
  state's name, never its angle, is the posture. A failed read means `foldable: false`.
- Android, shutdown: the AVD's `config.ini` must declare `hw.sensors.posture*`, `hw.sensors.hinge*` or `hw.device.foldable=true`.
  The display name is never used. The AVD folder is `ANDROID_AVD_HOME`, `ANDROID_USER_HOME/avd`, or `$HOME/.android/avd`.
- iOS: never foldable. T3 supports an iPhone Duo device type; this contract has no fold control on iOS.
- **Verified 5 Dec 2026 on a real Android 15 emulator** (adb 37.0.3, emulator 37.3.10, android-35 google_apis arm64-v8a): the booted
  `print-states` output (`CLOSED`, `HALF_OPENED`, `OPENED`, `REAR_DISPLAY_MODE` on a Pixel Fold, only `DEFAULT` on a Pixel),
  `print-state` and `sensor get hinge-angle0` parse as above. **Not verified:** the `config.ini` keys of a shut-down AVD.

If the check fails or times out the device is listed with `foldable: false`; detection never fails the list.

## Actions

`POST /api/devices/{id}/actions` takes a typed body `{type, ...fields}` (JSON, max 4 KiB) and answers `{ok: true, device: Device}`
with the state read back after the change (T3 reads settings back rather than trusting the request). `frame` is the one exception:
it answers the device row the call already listed, with no second list read, because the live screen polls it. Unknown `type` or
fields are `invalid_action`. `{id}` in the path is the only device selector; the body has no device id.

| `type` | Fields | Platforms | T3 |
| --- | --- | --- | --- |
| `screenshot` | none; answers `{ok, device, image}` where `image` is a PNG, base64, capped at 16 MiB before encoding | both | save screenshot |
| `frame` | none; answers `{ok, device, image}` where `image` is a PNG, base64, capped at 16 MiB before encoding; `device` is the row this call already listed, so the poll costs one list plus one capture | both | live screen poll (H20) |
| `tap` | `x`, `y`: finite numbers in 0 to 1, fractions of the screen | Android; iOS answers `action_unsupported` | tap |
| `swipe` | `x1`, `y1`, `x2`, `y2`: finite numbers in 0 to 1; `duration_ms`: integer 50 to 2000 | Android; iOS answers `action_unsupported` | swipe |
| `type_text` | `text`: 1 to 200 characters: ASCII letters, digits, space, `.` `,` `_` `-` `@` `:` `/` `+` `=`, and `\n` | Android; iOS answers `action_unsupported` | Type text; `\n` is Return |
| `rotate` | `value`: `portrait`, `landscape_left`, `portrait_upside_down` or `landscape_right` | Android; iOS answers `action_unsupported` | rotate; `setOrientation` |
| `button` | `value`: `home` (both), `back` or `recents` (Android only) | see value | Home, Back, Recents |
| `power_off` | none; boots nothing, shuts the device down | both | power off |
| `fold` | none; sets posture `closed` | foldable | Fold device |
| `unfold` | none; sets posture `opened` | foldable | Unfold device |
| `hinge` | `angle`: integer 1 to 179 | foldable | hinge angle control |
| `hinge_preset` | `preset`: `closed`, `half_open` or `open` | foldable | Closed, Half open, Open |

`tap` and `swipe` coordinates are fractions of the screen at the device's current orientation. The service reads the screen size
once per action with `wm size`, treats it as the natural portrait size, swaps width and height when the reported orientation is
`landscape_left` or `landscape_right`, and sends `round(fraction * (dimension - 1))`, clamped to the dimension. A failed or
unparsable size read is `tool_failed`. `type_text` splits on `\n`: each non-empty run is one `input text` command with every space
written as `%s`, and each newline is one Enter key event, run in order and stopping at the first failure. The allowed typing
characters are exactly the set in the table, because `adb shell` joins its arguments into one device-shell string; a disallowed
character is `invalid_action` before any process starts.

Not in this contract: iOS tap, swipe and typing (`simctl` has no touch or text input; pointer and typing exist for Android), Record
(the preview stream, H22 and H23), the tools drawer (H26: appearance, text size, location, permissions, push) and the agent CLI
(H27). They get their own contract.

`frame` reuses the `screenshot` argv and capture path with no new command, and `actions_for` lists it after `screenshot` for every
booted device of both platforms; on Android it is followed by `tap`, `swipe` and `type_text`. **Not verified on a real adb:** the
Android capture and the reused argv are covered only by the fake tools. The iOS frame was not run on a real simulator either; its
temp-directory cleanup is covered only by the fake `xcrun`.

### Hinge presets

Presets are named so the web never sends raw numbers for them. **Verified on a real Pixel Fold emulator, 5 Dec 2026:
Closed reads back 0 (closed), Half open 130 (half_opened), Open 180 (opened), and `hinge` 90 reads back 90. Not verified: the other
angles in the 1 to 179 `hinge` bound below.**

| Preset | Angle | Maps to |
| --- | --- | --- |
| `closed` | 0 | same as `fold` (posture `closed`). Outside the 1 to 179 `hinge` range, so only the preset or `fold` reaches it. |
| `half_open` | 130 | to confirm: 130 is the owner's preset; T3 itself takes any angle in the hinge range. |
| `open` | 180 | same as `unfold` (posture `opened`). Outside the 1 to 179 range, so only the preset or `unfold` reaches it. |

On the real Pixel Fold emulator verified 5 Dec 2026, `closed` reads back `0` (`closed`), `half_open` reads back `130` (`half_opened`), `open` reads back `180` (`opened`), and `hinge` `90` reads back `90`; the other angles in the 1 to 179 `hinge` bound and whether every Android device reports `half_opened` at 130 remain unverified elsewhere.
The service never derives a posture name from an angle: it reports the name the tool gave. `action_unsupported` is only for a platform/action combination the service refuses (iOS `rotate`, `tap`, `swipe`,
`type_text`, and `button` `back`/`recents`); a tool that rejects a value exits non-zero and the answer is `502 tool_failed`.

`fold` and `unfold` are required on every foldable. `hinge` and `hinge_preset` are listed for **every booted foldable**; there is no
further capability check. A tool that rejects a value is `502 tool_failed`, not `action_unsupported`. Failure leaves the previous
posture; the answer's `device.fold` is what the web shows.

## Person-class and 404

Reads (`GET /api/devices`, `GET /api/devices/{id}`, `GET /api/devices/tools`, `GET /api/devices/agent-access`) are local only and not Person-class. **Every write is
Person-class: all `POST /api/devices/{id}/actions` types**, including `screenshot` (it exposes the screen) and `power_off`, the
one `POST /api/devices/tools/agent-device/install`, and the agent-access writes (`PUT /api/devices/agent-access`, the request answer
and the grant revoke). A service started with a desktop shell has a person key: a request without it is
`403 person_required`. A shell-less service has no person key at all, so every write is `403 desktop_required`. Both refusals happen
before the body is read, before any process starts and before any download starts. The two shim routes are the exception: they are
outside the service credential and take only the per-run agent token (below).

These routes are always on, like the preview and media routes; there is no feature flag. An older service without the device routes
answers `404`: `GET /api/devices` opens no Device panel, the "+" entry after Review and comments is drawn **disabled with a short
reason**, and no error is shown. On `404 device_not_found` from a `{id}` route the web removes that device from its list and
refreshes. An empty `devices` array with `available: false` platforms shows the platform message, not a hidden feature.

## Security

| Rule | Requirement |
| --- | --- |
| Argv only | Every platform command is spawned as an argv array. No shell, no `sh -c`, no string interpolation, no `adb shell` with composed strings. |
| Command allowlist | A fixed table maps each action `type` to its exact `adb`, `emulator` or `xcrun simctl` argv. Anything not in the table is refused; a platform/action combination the service does not implement is `action_unsupported`. No client text becomes a command name, subcommand or flag. |
| Device ids | `{id}` is matched, as a whole string, against the list the service itself produced in the same call. Unlisted ids are `device_not_found`, and the client's text is never passed to a command; the service passes its own stored tool id: the booted AVD's adb serial (`emulator-5554`) for Android, or `android:<serial>` when the AVD name cannot be read; the simulator UDID for iOS. |
| Values | `angle` is an integer 1 to 179; pointer fractions are finite numbers 0 to 1; `duration_ms` is an integer 50 to 2000; `text` is 1 to 200 characters of the typing set (`A-Z`, `a-z`, `0-9`, space, `.` `,` `_` `-` `@` `:` `/` `+` `=`, `\n`), so no shell metacharacter reaches a `type_text` argv; enums are matched against the fixed sets above; the body is decoded against the typed schema before any process starts. |
| Timeouts | List: 10 s per list read. Action command: 12 s (T3's fold request uses 12 s), including the one `wm size` read a `tap` or `swipe` makes before its input command. Screenshot and `frame`: 15 s. An action reads the list once before the command and once again after it, so an HTTP action can take about 32 s (12 s plus two 10 s list reads). `frame` reads the list once and answers that row, so its worst case is about 25 s (15 s capture plus one 10 s list read). On a command timeout the process group is killed and the code is `tool_timeout`. |
| Output caps | Tool stdout and stderr are capped at 1 MiB each. Android screenshots stream through a 16 MiB stdout cap; over it the process is killed and the code is `tool_output_too_large`. iOS `simctl io` writes a file, so its size is checked **after simctl exits**; the 15 s screenshot timeout bounds how long simctl can write it. An oversized iOS file answers `tool_output_too_large`, but the process has already exited, so there is no kill. |
| No secrets in logs | Log the action type, device id, exit status and duration only. Never log request bodies, screenshots, paths from `$HOME`, or tool environment. Error `message` text is fixed copy, never raw tool output. |
| Tool absent | Android needs both `adb` and `emulator`; iOS needs `xcrun`. If a platform's tool is missing, that platform is `available: false` with `tool_missing`, and its actions answer `409 tool_missing` with the fixed copy below. The other platform keeps working. |
| One writer | One action per **tool id** at a time; a second is `409 device_busy`, even if the device's wire id changed between lists. |
| Scope | Local devices only. No hub proxy, no shell-exec route, no SSH, no remote hosts. (T3's own docs call a shell-exec hub route a hazard; this contract has none.) |

## Tool inspection and the agent-device install

`GET /api/devices/tools` is a local read, like the device list. It answers
`{tools: DeviceToolRow[], checked_at}` for the platform tools the device service already inspects
(`adb`, `emulator`, `xcrun`) and the optional `agent-device` row. A platform row is `ready` when its
program resolves on PATH and `missing` when it does not. For a ready row the service runs that tool's
own version argv once, under the same 10 s list timeout as the device reads: `adb version`,
`emulator -version` or `xcrun --version`. It keeps only the version token from the tool's own line
(`Version …` for adb, `emulator version …`, `xcrun version …`); a missing program, a non-zero exit, a
timeout or an answer without a recognisable token leaves `version` absent, and no raw output reaches
the row, a note or a message. `checked_at` is when the list ran those reads, as an RFC 3339 UTC
timestamp. The `agent-device` row is `missing` until the pinned version directory exists, `ready` when
it exists and `node --version` succeeds, and `failed` with the plain note "agent-device needs Node.js."
when the files are installed but Node is not. Its `version` is `0.21.44` once installed, and `required`
is `false`: the platform tools gate Continue, agent-device does not. The `update` state needs a
tested-version pin, which this contract does not have: the service reads installed versions only and
never sets it. There is no `latest` field, pin comparison or offline state.

`POST /api/devices/tools/agent-device/install` is the one install Orbyn runs. It is a `Person`
route, so it needs this launch's person key; a service token alone (an agent's, for example) is
refused with `403 person_required`, before anything is downloaded. The route takes an empty body
and is only ever called by the person's explicit click in the setup hub, never from a setting, a
startup step or a background check. Nothing runs automatically: no tool is installed or checked at
startup, and `GET /api/devices/tools` only inspects.

The install is pinned to `agent-device` `0.21.44` from
`https://registry.npmjs.org/agent-device/-/agent-device-0.21.44.tgz`, with npm's published
`sha512-yVRFB30s9XY5sabyygMZUN6sM/k7G6o/bO4PomwhqZKhNYp+7PHr0JHsSudNKY4ixR+mK/o+MAXid/Xw1xvXKQ==`.
The tarball is downloaded over HTTPS (a local test listener is the only other base URL, and is not
reachable from a release route), capped at 32 MiB, hashed with SHA-512, and compared with the pin in
constant time **before** any extraction. Redirects are refused, so the download cannot be sent to
another host; a hash mismatch writes nothing and answers one fixed install error. The pin proves
the bytes are the ones npm published for that version, not that the package is safe: the person's
click is the trust decision. The gzip archive
is then unpacked into a fresh `.tmp-<random>` directory under
`<data dir>/devices/agent-device/`; only regular files and directories under `package/` are
accepted, with no absolute path, no `..`, no symlink, hardlink or device entry, at most 5000
entries and at most 128 MiB unpacked. The temporary directory is removed on every failure, and a
completed unpack is renamed atomically to `<data dir>/devices/agent-device/0.21.44/`. A second
install of the same version is an idempotent success. One install runs at a time: a click while one
runs answers `409 install_busy` with "Another agent-device install is already running." The answer
is `DeviceToolInstallResult`: `{state: "done" | "failed", version?, error?}`.

No package script runs. The service never invokes npm, never runs a `preinstall`/`postinstall` or
any other lifecycle script, and never puts anything on the default PATH. The real
`bin/agent-device.mjs` exists only under Orbyn's data folder; running it later is the person's or
an agent's separate action, and it needs `node`. **Installing is not a sandbox**: the download and
unpack checks make the archive safe to write, but they do not contain the CLI or anything it does
later. The audit row `devices.agent_device.install` carries the pinned `version` and the `outcome`
only.

The setup hub's Tools step reads `GET /api/devices/tools` for the `agent-device` row; its platform
tool rows and their vendor steps stay on the Planned client. `missing` draws the row with Install and the download
note, and the click sends one `POST /api/devices/tools/agent-device/install` with no body, no
progress, no log and no second trigger while it runs. A `done` answer makes the hub read the tools
again rather than assume the row is ready; a `failed` answer shows the service's `error` sentence
under the row, keeps the row `missing` and offers Try again. `409 install_busy` and a `403` show the
service's own sentence and return the button to Install. A `failed` read (the files are installed
but Node.js is missing) draws the row's own `note` with no Install button, and Check again
re-reads. `ready` draws Ready and the version, with no install note. Continue gates only on the
required platform tools, never on agent-device. The platform tool rows' vendor steps and the
agent-access toggle remain Planned.

## Errors and codes

Body: `{code, message, ...}`. The web acts on `code` and shows `message`.

| Status | `code` | When |
| --- | --- | --- |
| 400 | `invalid_action` | Unknown `type`, bad or missing field, angle outside 1 to 179, fraction outside 0 to 1 or non-finite, duration outside 50 to 2000, empty or over-200 or disallowed text, body over 4 KiB |
| 400 | `invalid_input` | A shim body of the wrong shape, an empty or too-long agent name, a too-long reply, or turning agent access on |
| 401 | `agent_token_required` | A shim route with no `x-orbyn-agent-token` |
| 401 | `unknown_agent_token` | A shim route whose token is unknown or revoked |
| 403 | `agent_access_off` | The switch is off, the project override is off, or the agent-device CLI is not ready |
| 403 | `person_required` | A write on a service with a person key, with no valid person key on the request |
| 403 | `desktop_required` | A write on a shell-less service, which has no person key at all |
| 404 | `device_not_found` | `{id}` is not in the list the service produced |
| 404 | (route absent) | Service without devices; the web draws the disabled entry, with no error |
| 409 | `tool_missing` | `adb`/`emulator` or `xcrun` not installed, or not the right toolchain (Android: platform-tools and emulator; iOS: Xcode) |
| 409 | `device_not_booted` | Action needs a booted device (every action; a shutdown device lists none) |
| 409 | `device_busy` | Another action is running on this device |
| 409 | `install_busy` | Another agent-device install is already running |
| 409 | `device_changed` | The request's device is not the live device with that id any more |
| 409 | `no_active_run` | A shim token has no live run, as a warm token between runs does |
| 429 | `too_many_approvals` | The run already has the maximum waiting device requests |
| 422 | `not_foldable` | `fold`, `unfold`, `hinge` or `hinge_preset` on a device with `foldable: false` |
| 422 | `action_unsupported` | The platform/action combination is not implemented (iOS `rotate`, `tap`, `swipe`, `type_text`, and `button` `back`/`recents`) |
| 502 | `tool_failed` | The tool exited non-zero or its result could not be read; `message` is fixed copy |
| 504 | `tool_timeout` | A timeout above elapsed |
| 413 | `tool_output_too_large` | Output cap above exceeded |

### Fixed copy

The service's `message` is exactly one of these strings; raw tool output never reaches a client. A list that fails or times out is
not an HTTP error: that platform answers `available: false` with code `tool_failed` and the last row's message.

| `code` | Message |
| --- | --- |
| `invalid_action` | "That action is not valid." |
| `person_required` | "This action needs the person at the desktop app." |
| `desktop_required` | "This action is only available in the desktop app." |
| `device_not_found` | "That device is no longer there." |
| `tool_missing` (Android) | "Android tools were not found. Install Android platform-tools and the emulator." |
| `tool_missing` (iOS) | "Xcode was not found. Install Xcode, then try again." |
| `device_not_booted` | "Start the device first." |
| `device_busy` | "Another action is running on this device." |
| `install_busy` | "Another agent-device install is already running." |
| `not_foldable` | "This device does not fold." |
| `action_unsupported` | "This device cannot do that." |
| `tool_failed` | "The device tool could not do that. Try again." |
| `tool_timeout` | "The device did not answer in time." |
| `tool_output_too_large` | "The device sent more than Orbyn can read." |
| list `tool_failed` | "Couldn't read the devices. Try again." |

## Commands (argv)

Every command is spawned as an argv array. The device id and tool id are the service's own, and only a validated enum, a bounded
number, a normalized fraction or a safe typing run fills a client value. **Not verified on a real machine** (except the 5 Dec 2026 Pixel Fold checks on `print-states`/`print-state`, `hinge-angle0`, hinge presets `0`/`130`/`180` and `hinge` `90`, and the 1 Dec 2026 H26 iOS simulator tools run).
The `wm size`, `tap`, `swipe` and `type_text` rows are marked UNVERIFIED: none was run against a real
emulator.

| When | Argv |
| --- | --- |
| List AVDs | `emulator -list-avds` |
| List running Android | `adb devices` |
| Booted AVD's name | `adb -s <serial> emu avd name` |
| Android version | `adb -s <serial> shell getprop ro.build.version.release` |
| Android orientation | `adb -s <serial> shell dumpsys input` (`SurfaceOrientation`) |
| Android fold support/state | `adb -s <serial> shell cmd device_state print-states`, `adb -s <serial> shell cmd device_state print-state` |
| Hinge angle read | `adb -s <serial> emu sensor get hinge-angle0` |
| Screen size (UNVERIFIED) | `adb -s <serial> shell wm size` (`Override size:`, else `Physical size:`) |
| List simulators | `xcrun simctl list devices --json` |
| `screenshot` Android | `adb -s <serial> exec-out screencap -p` |
| `screenshot` iOS | `xcrun simctl io <udid> screenshot --type=png <service temp file>` |
| `frame` Android | `adb -s <serial> exec-out screencap -p` (the screenshot row; `frame` adds no command) |
| `frame` iOS | `xcrun simctl io <udid> screenshot --type=png <service temp file>` (the screenshot row; `frame` adds no command) |
| `rotate` Android | `adb -s <serial> shell settings put system accelerometer_rotation 0`, then `adb -s <serial> shell settings put system user_rotation <0-3>` |
| `button` Android | `adb -s <serial> shell input keyevent KEYCODE_HOME` / `KEYCODE_BACK` / `KEYCODE_APP_SWITCH` |
| `tap` Android (UNVERIFIED) | `adb -s <serial> shell input tap <px> <py>` after the screen size read |
| `swipe` Android (UNVERIFIED) | `adb -s <serial> shell input swipe <x1> <y1> <x2> <y2> <duration_ms>` after the screen size read |
| `type_text` Android (UNVERIFIED) | `adb -s <serial> shell input text <run>` for each non-empty run (a space is `%s`), and `adb -s <serial> shell input keyevent KEYCODE_ENTER` for each `\n`, in order |
| `button` iOS home | `xcrun simctl launch <udid> com.apple.springboard` (SpringBoard comes to the front; `simctl ui` has no `home`, it exits 117 on Xcode 27.2) |
| `power_off` Android | `adb -s <serial> emu kill` |
| `power_off` iOS | `xcrun simctl shutdown <udid>` |
| `fold` / preset `closed` | `adb -s <serial> emu fold` |
| `unfold` / preset `open` | `adb -s <serial> emu unfold` |
| `hinge` / preset `half_open` | `adb -s <serial> emu sensor set hinge-angle0 <angle>` (`half_open` uses 130) |

The `frame` rows are the screenshot rows and add no argv of their own. **Not verified on a real adb**, and iOS was not run on a real simulator; the capture path is covered by the fake tools, including the iOS temp-directory cleanup.

iOS `rotate`, `tap`, `swipe` and `type_text`, and iOS `button` `back`/`recents`, are `action_unsupported`; iOS is never foldable, so
its fold actions are `not_foldable`.

## Not in the beta

- **3D device model.** Owner ruling: no 3D. T3's 3D view of the iPhone Duo (and its 3D assets) is excluded; the web builds 2D fold and
  hinge controls only: Fold, Unfold, a hinge slider (1 to 179) and the three presets.
- Physical devices, SSH hosts, Expo hosted sessions and Simlock pools (H28 to H30), and mobile viewing (H32).
- Stance poses for the Duo (`book`, `laptop`, `tent`, table and face-up controls): T3 has them, this contract reports `tent` and
  `flipped` as read-only postures and sets none of them.

## Planned service pieces

Tool inspection and the one agent-device install are defined above and built, and the agent-access state and decisions have their
own routes below and their own web client (`agentApi.ts`). The frames also draw a latest-tested version comparison, the setup hub's
access toggle, restarting a frozen or crashed device, the live screen and its input, and the agent that may be driving a device.
This document does not define those remaining routes, so `web/src/features/devices/planned.ts` declares them as clearly
marked typed clients. `DevicesPlannedApi` holds status, tools, check, install, setAccess, restart and versions. Its phase-2 surface
is additive at the end of the file: `DevicesLivePlannedApi` holds `stream` (PNG frames and the agent's cursor), `pointer` (tap,
swipe and scroll in normalized screen coordinates), `typeText` (text, with `\n` for Return) and `agentState` (read, `take_over`,
`hand_back`). For the latest-tested comparison, the setup hub's access toggle, restart, iOS pointer/typing and agent state **there is
no production implementation**: the planned client answers `null` and sends nothing, so the UI draws the frame's Planned or
unavailable state. (Android pointer and typing are wired in production to `tap`, `swipe` and `type_text` as described below, though untested against a real `adb`.) The dev-only mock
(`web/mock/devices.ts`, `createDevicesPlannedMock`) answers for tests and the preview. The service's two tool routes are built, and
the web setup hub uses them for the optional agent-device row and its one install; its platform tool rows and the setup hub's
access step still draw Planned.

`stream` now has a production implementation, `web/src/features/devices/liveStream.ts`. When the detail's `actions` list `frame` it
polls `POST /api/devices/{id}/actions` with `{"type":"frame"}`: one capture per call, one request in flight, the next poll 400 ms after
the previous answer (about 1 to 2 frames a second at most). A `device_busy` answer waits 1 s and retries without counting a failure;
other failures back off 1 s, 2 s, 4 s and 8 s and give up after five in a row; a hidden window does no frame work until it is visible
again. A detail without `frame` answers `null`, so the live screen stays Planned. **Not verified against a real adb or simulator**;
iOS has not run on a real simulator. Only `agentState` remains Planned across all platforms (`pointer` and `typeText` are wired for booted Android via `tap`, `swipe` and `type_text`, and answer `null` on iOS because `simctl` has no touch or text input). The dev-only mock (`web/mock/devices.ts`, `createDevicesPlannedMock`) answers for
tests and the preview, including the frames, pointer, typing and agent state. On the service side, `Device.state` defines `booted`, `shutdown`, `booting`, `frozen` and `crashed` (see "Device" above, though iOS never reports `frozen`/`crashed` and `Booted`/`Shutdown` cover most UI flows today).

## As built

**Web (Beta; the Devices entry and panel are drawn from the service's answer, not from the list having rows — see Launcher and Tab host below; built against the mock and the service contract, not run against a real service).**
`web/src/features/devices` holds the typed client interface (`contract.ts`), the real HTTP client (`api.ts`), the planned client
(`planned.ts`), the production live screen (`liveStream.ts`), the panel (`DevicesPanel.tsx`), the per-device view (`DeviceView.tsx`), tabs (`DeviceTabs.tsx`), the float
(`FloatingDevice.tsx`), the setup pages (`setup/`) and the dev-only live frames (`DevicesLivePreview.tsx`). The mock is
`web/mock/devices.ts` (`createDevicesMock`, `createDevicesPlannedMock`); the dev-only route `#/preview/devices?frame=<id>`
installs it, and `scripts/assert-no-previews.mjs` fails a build that ships the route, the mock or the Planned preview screens.

- **Launcher (device-launcher, device-launcher-disabled).** Devices sits after Review and comments with a Beta pill and opens the
  Devices tab. A phone does not draw the row. When `GET /api/devices` answers `404`, the row is drawn disabled with the reason ("Devices
  are not available on this service.") and no tab opens; any other failure leaves it out. With no available platform, the row stays
  enabled only while the Planned setup client answers; it opens the setup hub. Otherwise it is disabled with the platform's sentence.
- **Tab host (device-panel-list, device-none, device-picker, device-reading-*, device-gone, device-running,
  device-frozen, device-crashed, device-shutdown, device-narrow-panel, device-narrow-window).** The first open shows the setup hub
  when no platform is available and the Planned setup client answers, otherwise the list (a remembered last device opens that device
  instead). The list is the picker: nothing is selected until a row is
  chosen. An empty list says "No devices are listed."; an unavailable platform shows its sentence above the other platform's devices.
  While the per-device detail read runs the panel says "Reading what this device can do…" and draws no toolbar; a failed detail read
  says "Could not read what this device can do." for any code. A `404 device_not_found` from that read or a write removes the device,
  clears its tab, shows the service's sentence and reads the list again. Running, Starting, Not responding, Stopped and Shut down
  get the bar and stage the frames draw (`booting` renders as Starting with the Starting stage, and any unrecognized state word is
  shown as Unknown). The frozen
  and crashed overlays call the Planned restart method (no production implementation). Record, Type text and Device tools stay Planned
  pills; the Live screen pill leaves only once its stream answers `true` for a detail that lists `frame`.
- **Per-device tabs and float (device-tabs, device-tab-rename, device-float, device-float-docked-hint).** Each open device is a tab
  inside the Devices tab; closing a tab never shuts the device down. `+` lists the other devices from the service (with the same
  state labels: Running, Starting, Not responding, Stopped, Shut down, or Unknown) and opens one. A tab
  menu holds Float over chat, Rename, Device tools (Planned), Setup and tools…, Agent access… (Planned) and Shut down. Double click or
  Rename edits the person's label inline (Return saves, Escape cancels, an empty label goes back to the device name). Float opens a
  fixed window over the chat with a draggable title, a resize corner and Dock. The window shows the live screen the docked tab
  streams (device-float, -starting, -stopped, -no-frame): the same poll, one PNG at a time 400 ms after each answer, nothing asked while
  hidden, "Starting the live screen…" before the first frame, "The live screen stopped. Try again." with Try again after five failures or
  a terminal answer, and the old Planned sentence when the detail does not list `frame`. It is view only (no taps, no Type text);
  Dock is the control path. Tested in jsdom with mocked clients only (`FloatingDeviceLive.test.tsx`), not on a real device or simulator.
  Tab labels, the open tabs, the last device and the float
  place are per-person UI state in `orbyn.prefs.v1`; `readJson`/`writeJson` catch browser-storage failures and damaged values are cleaned
  on load.
- **Setup hub (device-setup-hub, -platform-windows, -tools-ios(-missing), -tools-android, -installing, -failed, -access, -done).**
  Platform, Tools and Agent access, then a ready summary with Open. iOS is dimmed with its reason off a Mac. Orbyn installs no
  toolchain: each tool row says Ready, Missing or Needs an update, Show steps opens the vendor's instructions with the command and its
  domain, and Check again re-reads. agent-device is optional and is the one row Orbyn installs: `GET /api/devices/tools` supplies its
  Missing, Ready or Failed state, Install sends one Person-class POST with no progress, bar or log, a done answer re-reads the route,
  a failed answer shows the service's error sentence with Try again, and a 409 or 403 shows the service's own sentence. A failed read
  (Node.js missing) shows the row's note and no button. Continue gates only on the required platform tools, never on agent-device.
  Agent access is off until turned on; the step always resolves off in production (Planned). The hub is also reachable from the tab
  menu after setup.
- **Tool versions (device-tool-versions, -checking, -offline, -steps).** A row per tool with its installed and latest tested version,
  Ready, Update available or Not checked; Show steps opens the vendor's steps with a Copy command and an official link; Check now
  re-reads. Offline keeps the installed versions and hides any update claim. With no Planned client every row and the check are Planned.
- **Toolbar and fold (H24, H25; existing).** Android, booted: Back, Home and Recents (`button`), Rotate, Screenshot, Power off. iOS,
  booted: Screenshot and Power off only; Rotate and Home are disabled and marked Planned. The service does implement iOS `button home`
  (`xcrun simctl launch <udid> com.apple.springboard`); the web hides it. iOS devices are never foldable in the UI and show no fold or hinge control. Controls appear only when the device's `GET /api/devices/{id}` `actions` lists them. A device that is not
  `booted` shows no controls. The bar shows the orientation the service reports (Portrait, Landscape left, Portrait upside down,
  Landscape right), and Rotate sends the next one in the contract's order; with no reported orientation it sends `landscape_left`
  (the first next from portrait) and the bar shows none. Fold, Unfold (one shows at a time by the returned posture; both when it is unreported), a hinge slider 1
  to 179 with a Set angle button, and the presets Closed, Half open and Open (`hinge_preset`, never a raw number). The panel shows the
  posture and angle the service answered (`Open · 180°`), whatever the request was, and never assumes `half_opened` at 130. The
  fold frames (`device-fold-*`) stay for phase 3.
- **Live screen and input (device-input-touch, -text, -android, device-agent-driving, -tools, -paused; H22, H23, H27; live screen and service pointer/typing built, web input and agent Planned).**
  `DeviceView` asks `devicesLivePlannedApi()` for a stream when a device is booted. Production returns `liveStream.ts`: when the
  detail's `actions` list `frame` it polls the built `frame` action (one request in flight, the next 400 ms after the previous answer,
  about 1 to 2 frames a second at most) and draws each PNG in the stage. A booted device whose detail lists `frame` but has no first
  frame yet says "Starting the live screen…"; a stream that gives up after five failures (or a terminal `device_not_booted`,
  `device_not_found`, `person_required`/`desktop_required`) says "The live screen stopped. Try again." and offers Try again, which
  restarts it. A `device_busy` answer waits 1 s; the poll pauses while the view's own write is in flight and while the window is
  hidden, a write waits for the frame already in flight and polling resumes after it, and an abort drops a late frame. The Live screen Planned pill leaves the list only once the stream answers `true`, so a
  device whose detail does not list `frame` keeps "No screenshot yet. The live screen is Planned." while Screenshot, Rotate, the
  Android buttons, Power off and the fold controls keep working. **The live screen has not run against a real adb; iOS has not run on
  a real simulator.** The web sends pointer and typing for Android: tap, swipe and scroll (a vertical swipe) become `tap`/`swipe`, typed text becomes `type_text` in pieces of at most 200 characters, each after the frame in flight and retried on `device_busy`; the client refuses text the service would refuse. For a device whose detail does not list the action (iOS) it answers `null` and sends nothing. The driving agent stays Planned. The service does accept `tap`,
  `swipe` and `type_text` for booted Android devices, listed after `frame`; iOS refuses them with `action_unsupported` and never lists
  them. The service tests below cover that path. The dev mock answers with PNG frames: the stage
  draws the frame, a tap/swipe/scroll sends normalized pointer coordinates, `Type text` opens a field under the device (Send, or
  Return sends `\n`), and a driving agent shows its cursor and a chip with Take over; touching the screen or taking over pauses it and
  Hand back returns control. The rail is dimmed while an agent drives. `initialTyping`/`initialText` are the dev preview's only
  entrance to the typing frame; the app never passes them. The preview frames are `DevicesLivePreview.tsx` behind
  `#/preview/devices?frame=<id>`: touch, text, Android controls, agent driving, the agent's four thread tools and paused. Record, the
  tools drawer and agent permission stay Planned.
- **One click, one write.** A ref guards every write, the controls are disabled while one runs, and a failure shows the app's own
  sentence plus the service's message, capped, with Try again. `404 device_not_found` drops the device, clears its tab, shows the
  service's sentence and reads the list again. All writes go through the Person route
  `POST /api/devices/{id}/actions` (`web/src/api/personKey.ts`).
- **Text.** Device names, tab labels, versions, tool names and messages are cut (names 60, messages 160 to 200 characters) and rendered
  as text; states, platforms, orientations and postures are looked up in `Map`s so a service-chosen key such as `__proto__` is
  Unknown (or, for orientation, not shown). Vendor links are used only when they are `http(s)` URLs. Device ids come only from the list.

- **Device tools drawer (H26; device-tools-appearance, -text, -accessibility, -location, -permissions, -push,
  -push-android, -platforms, -unavailable).** The Device tools pill under the device opens a drawer over the panel. It has the six tabs
  the frames draw (Appearance, Text, Accessibility, Location, Permissions, Push) and an info action with the "Device tools by
  platform" table. Opening it reads `GET /api/devices/{id}/tools` through `web/src/features/devices/toolsApi.ts`; once that answers, the
  pill reads "Device tools" instead of "Device tools · Planned". Every control is labelled Not verified; Push on Android says "Not
  available on Android" and offers nothing to send, while the rest of the tabs keep working. The drawer draws only the controls
  `DeviceToolsState.controls` lists (a control a platform lacks is hidden, never disabled): an iPhone has no Reduce motion, Android has
  no Bold text, and Android has no Push. Each press sends one typed `DeviceToolChange` on `PUT /api/devices/{id}/tools` behind a busy
  guard, and the answer's state is what the drawer shows next; a field the service could not read is `null` and reads Unknown. Text is
  the one 12-step scale, Default at step 3 on Android and at step 4 on iOS (step 4 reads "Large (Default)", step 3 "Medium", and the Default button sets the platform's own step). Every iOS step is its own category, so no step carries a repeated-size note. Location keeps both coordinate fields
  empty until something is remembered; Android refuses a clear with the service's sentence. Permission rows read `<app> · Unknown`
  with "Orbyn can’t read these back from the device." Push counts the payload against 4,000, lists the installed apps the state reports,
  checks for an `aps` object before sending, and shows only "Sent." or the fixed refusal. A `404` read means an older service: the drawer
  keeps the Planned label and draws the unavailable note with no control. Without the person key every write control is absent. Nothing
  here changes Orbyn's own appearance. Show elements reads `GET /api/devices/{id}/elements` (see the routes below) from the Accessibility tab on Android, on a Read screen / Read again press only; on iOS
  the tab draws one disabled Planned row with its reason and never calls the route.
- **Start and restart (built, not run against a real simulator or emulator).** `POST /api/devices/{id}/start` and `POST /api/devices/{id}/restart` take
  an empty body and answer the `Device` row read back after the call. Person-only (the person key, like every device write), local only,
  gated by the same flag as the other device routes, and never reachable through the agent shim: an agent gets no start or stop through the REST route. The agent's one start is the gated MCP tool `orbyn_device_open` (see the agent tools section), ruled on 4 Dec 2026, which supersedes the 2 Dec decision that no tool starts a device. The id is
  matched to the list this call builds (unknown or gone is `device_not_found`, 404), and only the listed UDID reaches argv. iOS: start is
  `xcrun simctl boot <udid>`; restart is `xcrun simctl shutdown <udid>` then the boot. Simctl's exit 149 ("already in that state") counts as
  success. Orbyn never opens Simulator.app. Android is described below. One call runs per device at a time
  (`device_busy`, shared with actions), and one start or restart per device is accepted every 10 seconds, kept in memory; a call inside
  the window answers `429 device_start_rate_limited` ("That device was just started. Wait a few seconds."). Each call that reached a
  listed device writes one audit row, `devices.start` or `devices.restart`, with the device id, platform and outcome only (no path or tool
  text). **Unverified:** `simctl boot` and its exit 149 were run only against the fake tool in `crates/orbynd/tests/fixtures/devices-fake-tool.js`
  (its `boot_fail` file picks the exit code), never a real simulator; the list may still read `Booting` right after the call.
- **Shutdown (built, fake tool only).** `POST /api/devices/{id}/shutdown` takes an empty body and answers the `Device` row read back
  (`state: "shutdown"`). Person-only (the person key, like every device write) and never reachable through the agent shim (an agent uses
  the gated `orbyn_device_power_off` MCP tool). It needs a listed `booted` device (unknown/gone is `404 device_not_found`, non-booted is
  `409 device_not_booted`, missing platform tool is `409 tool_missing`, another running action is `409 device_busy`), shares the
  one-writer-per-device guard (`device_busy`) and the same shutdown path as `power_off` (`xcrun simctl shutdown <udid>` on iOS,
  `adb -s <serial> emu kill` plus owned-emulator expected-stop/wait on Android), has no start rate cap, and writes one `devices.shutdown`
  audit row with device id, platform and outcome for any listed device. **Unverified:** the `/shutdown` route ran only against the
  stand-in `adb` and `xcrun` tools (`crates/orbynd/tests/devices_preview/devices.rs`), never a real simulator or emulator.
- **Android start and restart (slice 2, built, fake tool only).** The same routes, answers and guards (id matched to the live list, `device_busy`,
  the 10 second cap, audit rows `devices.start` / `devices.restart`, person and local only, never from the agent shim). **Start** spawns
  `emulator -avd <name> -no-snapshot-save` as a long-running child (`devices/android_start.rs`): null stdin, stdout and stderr to
  `<data dir>/devices/emulators/<name>.log` (emptied at each start and again when it passes 4 MiB), its own process group and
  `kill_on_drop(false)`, so a core restart leaves it running. `<name>` is never client text: it must be a line of the live
  `emulator -list-avds` and match `^[A-Za-z0-9_.-]{1,64}$` (no leading `-`), else `404 device_not_found` and nothing runs. A start of an AVD
  that is already running (ours or the person's) answers `409 device_already_running` ("That emulator is already running."); a start while
  another emulator we own is still booting answers `409 emulator_still_booting` ("Another emulator is still starting. Wait for it to
  finish."). The answer is the row read back: `booting` while our child is up and `adb` does not list it yet. **Restart** is stop then
  start: `adb -s <serial> emu kill` (serial from the live `adb devices`), a bounded wait (4 s) for the emulator to end, and, only if we
  own the child, SIGTERM then SIGKILL to our own pid (2 s each); an emulator that will not end answers `504 tool_timeout`.
  **Ownership.** Each emulator we spawn is kept in memory as `{avd, pid, started_at_unix, expected_stop}` and in the sidecar
  `<data dir>/devices/emulators/<name>.json` with the process start time the OS reports (`/proc/<pid>/stat`, else `ps -o lstart=`). A pid is
  signalled only while the OS still reports that exact start time, so a reused pid is never touched; an emulator the person started has no
  sidecar and is only ever stopped through `adb emu kill`. A restarted core reads the sidecars on its first list or start, adopts a
  matching live pid and polls it every 3 s; a sidecar that no longer matches is deleted and never signalled. **Crash.** `expected_stop`
  is set before any stop we ask for. An exit without it, other than exit code 0 (the person closing the window), is `crashed`: the
  row is `state: "crashed"` with `exit_code` (a signal is 128 plus its number; absent after a core restart, where only the pid's
  disappearance is seen) and `ended_secs_ago`, kept in memory until the next successful start of that AVD or ten minutes. Android
  only; a simulator that shuts down on its own stays plain `shutdown`. **Unverified:** everything above ran only against the fake
  tool (`emulator_exit`, `emulator_signal`, `emulator_boots`, `emulator_ignore_term`, `emu_kill_ignored` files in
  `devices-fake-tool.js`), never a real emulator: the real `emulator` flags, how long it takes to release the AVD after `emu kill`
  (a start right after may fail and read `crashed`), `ps -o lstart=` on macOS and `/proc` start times on Linux, and the exit codes
  a real crash gives are all unconfirmed. Windows spawns the child but records no start time, so it is never signalled or adopted.
- **Device tools routes (H26, built, wired in the web, run against a real iOS simulator, Android against the stand-in `adb`).** `web/src/features/devices/toolsApi.ts` calls the three routes with the generated bodies (`DeviceToolsState`, `DeviceToolChange`, `PushOutcome`); `GET /api/devices/{id}/tools` (Local read) answers
  `DeviceToolsState` for a booted device: `controls` lists what the platform offers (a control it lacks is hidden, never disabled) and a field
  it cannot read is `null`. `PUT /api/devices/{id}/tools` takes one `DeviceToolChange` (JSON, max 4 KiB), writes it, and answers the state
  read back; `POST /api/devices/{id}/push` (iOS only, JSON, max 32 KiB) takes `{app, payload}` and answers `{ok, reason?}`. Both writes are
  Person-class, share the one-writer-per-device rule with the actions (`device_busy`) and are never reachable through the agent path.
  Every value is looked up or validated (`invalid_action`), no client text reaches argv, and no tool text reaches a message. An app id must be
  an installed user app the device itself lists; permission ids, places and text steps come from fixed tables. Text size is one 12-step scale
  with Default at step 3 on Android and step 4 (`large`) on iOS; Android maps it to a fixed `font_scale` table, and iOS maps steps 1 to 12 one to one to its categories `extra-small` through
  `accessibility-extra-extra-extra-large`, read back without regard to case (`simctl` prints `extra-Small` and `Small`). A text size the service cannot read answers the platform's default step. A simulated location cannot be read
  back from either platform, so the service answers the last place or coordinates it set (in memory, forgotten on restart). Android permission
  rows read their runtime decision from `adb shell dumpsys package <pkg>` (one read per listed app, at most 20): a `granted=true` line under
  `runtime permissions:` is `grant`, `granted=false` is `revoke`, and a permission not listed there, an unparseable dump or a failed read stays
  `null` (Unknown); `asked_once` is always `null`. iOS has no `simctl` read, so every iOS permission row stays `null` (Unknown). This ran on a real iOS simulator, 1 Dec 2026 (parity H26 records each answer): the tools read, appearance, increase
  contrast, content size and location set and clear answered 200 with their state read back, and an independent `xcrun simctl ui` read
  agreed on appearance, contrast and content size; reduce motion and bold answered 422 `action_unsupported`; a permission grant, revoke
  or reset and a push write answered 200, but `simctl` reads neither a permission nor a location back, so neither state was observed, and
  no notification was delivered. Not verified: every `adb` command in `tool_settings_table.rs` on a real emulator or device. On a Mac where `xcode-select` points at the command-line tools, `xcrun simctl` fails; the service then retries that call once with `DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer` when that folder exists, remembers that it worked, and never takes the folder from a client or overrides a `DEVELOPER_DIR` the environment already sets. A push checks the app id and the payload (4000 characters, a JSON object with an `aps` object) before it lists any device; both failures answer the same `invalid_action`, so they cannot be told apart from outside, and the web checks the payload itself before it sends.
- **Show elements read (H26, built against the fake `adb` only).** `GET /api/devices/{id}/elements` (Local read, no body) answers
  `{elements: [{label, role, bounds: {left, top, right, bottom}}], truncated}` for a booted Android device, from `adb -s <serial> exec-out uiautomator dump /dev/tty`.
  Only nodes with a description or text are listed (a container is not), `label` is the description else the text on one line, `role` is the
  widget class without its package, at most 500 elements are sent in tree order and `truncated` is true when more were on screen, a label is cut to 200
  characters, a password field answers `[hidden: password field]`, and every label has secrets hidden with the locked set (`[hidden: <label>]`, no setting
  reaches it). A node whose bounds do not parse is skipped. Errors are the usual fixed copy: iOS 422 `action_unsupported`, an unlisted id 404
  `device_not_found`, a shutdown device 409 `device_not_booted`, a missing tool 409 `tool_missing`, a failed tool or a dump with no complete hierarchy 502
  `tool_failed`, a hang 504 `tool_timeout`, over 1 MiB 413 `tool_output_too_large`. It takes no writer slot. **Not verified:** the dump was never run on a real
  adb or emulator, so the real output shape, the `/dev/tty` form and the time it takes are unconfirmed; the web's Accessibility tab is the caller (built against the web mock and the stand-in adb only): on Android it draws the list (label, role and box as `Role · W × H · at left, top`) and reads **only when the person presses Read screen** (or **Read again** after the first read), never on open or when the device comes up; while a read is out it says "Reading the screen…", disables the read button and dims the earlier list; an empty list is the muted line "Nothing on the screen has a label."; a truncated list reads "500 elements, more were on the screen" and ends with "Showing the first 500 elements."; a failure draws the service's own sentence in red with the read button still on; on iOS it draws one disabled, off Show elements row with a Planned chip and "iOS has no command that reads the element tree." and never calls the route. The outline switch is gone from the Android pane (the service has no change for it and outlines need a live screen).
- **Agent permission (H27; device-agent-permission, -lead, -granted, -revoked, -off).** Agent access is off by default and only the
  person's switch turns it on; reading the client never grants anything. The service routes exist: the shim opens a request, the
  person answers Deny, Allow once or Allow for this thread, and revoking drops the grant while the device keeps running. The shim
  and its `PATH` wiring are built too (below). The web has the real client (`web/src/features/devices/agentApi.ts`): the switch
  reads and writes `GET`/`PUT /api/devices/agent-access`, the card sends one answer, and the client can `DELETE` the grant. The lead
  answer, the running-as Device chip ("Claude Code · this thread") and the revoked and off messages are drawn from the same typed
  state. The production app still mounts no screen for this real setting (the design leaves where it lives unsettled), and the release
  switch still refuses `true`, so access resolves off today. The frames are preview-only; the setup hub keeps its Planned access step.
- **Agent access state (H27).** `GET /api/devices/agent-access` is a Local read for the environment or one `?project=` scope,
  answering `AgentAccessState` (`enabled`, `request`, `grant` and an optional `reason`). Access is on only when
  `enable_agent_device_access` is on and the H21 agent-device install is `ready` (files present and Node works); a switch that is on without a working CLI answers
  `enabled: false` with "Install agent-device first.". `request` is the newest waiting request in scope and `grant` the newest thread
  grant, each with its thread when there is one. The setting still refuses `true`, so the state is off today. A debug build started with `ORBYN_E2E_AGENT_DEVICE_ACCESS=1` accepts `true` so the real end-to-end spec can run the agent path; the variable is compiled out of release builds, where the setting stays refused. The web client reads the route on open and on
  focus/visibility, and a `404` is the older-service Planned note. The Devices panel draws `request` as a card above its device list (and a lead-answered `grant` as one line), and the Devices tab shows a count while it waits; the state carries one request, so the count is at most 1.

**Planned.** iOS pointer and typing, agent
driving and its permission (H27), the Devices settings frames, and the latest-tested half of the version check,
restart. The agent-access service routes are built and the web client and preview now call them; the release switch still refuses
`true`, so access stays off in a shipped build. The live screen itself is built: when
the detail lists `frame` the web polls the built `frame` action (`{"type":"frame"}` on `POST /api/devices/{id}/actions`), one list plus
one capture per poll and no read-back, about 1 to 2 frames a second, with a hidden window paused. **It has not run against a real `adb`,
`xcrun` or simulator.** `agentState` still answers `null` in production (while Android pointer and typing use `tap`/`swipe`/`type_text`, and iOS returns `null`). The web draws the remaining live frames, the
tools drawer from the built routes and the agent permission frames against the real client's dev mock; the
agent permission flow's screen placement still shows its Planned state. Show elements is drawn from the same mock.
These services are not started; the device list, detail and actions service is built but not run against `adb`, `xcrun` or a real
device.

Resolved where the doc was silent: the screenshot answer is `{ok, device, image}`; Rotate takes the value the client chose (the service does not cycle); the unfold step uses the `unfold` action, not `hinge_preset: open`; the hinge slider starts at the reported angle or 90.
The H26 tools drawer now uses the built routes; its controls, the 12 text-size steps (Default is step 3 on Android, step 4 on iOS), the short place list,
Ask/Allow/Deny as reset/grant/deny and the 4000-character push cap come from the service contract. H27's access writes now have a
production web client (`agentApi.ts`) and its read/write/answer paths are jsdom-tested against a mock; the switch still resolves off
until the service enables it. Show elements has a service read (Android only, fake adb only) that the Accessibility tab calls on a Read screen / Read again press; outlines over a live screen stay unbuilt (no service change).
Not verified: every route and field against a real service other than the H26 device tools routes (iOS simulator, 1 Dec 2026) and the 5 Dec 2026 Pixel Fold checks (`print-states`/`print-state`, `hinge-angle0`, hinge presets 0/130/180 and `hinge` 90); remaining `adb` behavior and `xcrun simctl` calls outside those checks, the remaining angles in the
1 to 179 bound, the `wm size` output shapes, the `frame` capture, and the `tap`, `swipe` and `type_text` commands remain unverified.

**Service (built; its device tools ran against a real iOS simulator, parity H26, and nothing else has run against real tools).** `crates/orbyn-core/src/devices` owns the list, detail and action calls, the fixed
argv table, the one-writer set, tool inspection, the agent-device install, the agent-access state and the request/grant decisions;
`crates/orbyn-core/src/agents/runtime/agent_access.rs` owns the run's token file and shim and the engine environment that names them;
`crates/orbynd/src/routes/devices/devices.rs` owns `GET /api/devices`, `GET /api/devices/{id}`, `POST /api/devices/{id}/actions`,
`POST /api/devices/{id}/start`, `POST /api/devices/{id}/restart`, `POST /api/devices/{id}/shutdown`, `GET /api/devices/tools`,
`POST /api/devices/tools/agent-device/install`, `GET /api/devices/{id}/tools`, `PUT /api/devices/{id}/tools`,
`GET /api/devices/{id}/elements`, `POST /api/devices/{id}/push` and `GET /api/devices/agent-access`, and
`crates/orbynd/src/routes/devices/agent_device.rs` owns the shim, answer, switch and revoke routes below. The contracts are `Device`,
`PlatformStatus`, `DeviceList`, `DeviceDetail`, `DeviceActionType`, `DeviceActionInput`, `DeviceActionOutput`, `DeviceToolRow`,
`DeviceToolList`, `DeviceToolState`, `DeviceToolInstallState`, `DeviceToolInstallResult`, `AgentAccessState`, `AgentDeviceRequest`,
`AgentDeviceGrant`, `AgentGrantScope`, `AgentGrantBy`, `AgentDeviceStatus`, `AgentDeviceDecision`, `AgentDeviceRequestInput`,
`AgentDeviceOpened`, `AgentDeviceState`, `AgentDeviceAnswer` and `AgentAccessSetting` in
`crates/orbyn-contracts/src/devices/mod.rs`.

- **Verified, with fake `adb`, `emulator` and `xcrun` programs:** every parser (including the `wm size` override and physical
  lines), the argv for every action and refusal (unknown type, extra field, angle 0/180/1000/-1, body over 4 KiB, unlisted ids
  answered `device_not_found`, injection-shaped ids starting no process, iOS `tap`/`swipe`/`type_text` refused), a `frame`
  answering the listed device with one capture and no second list read, pixel math in portrait and landscape and the override
  preference, the `type_text` split with spaces and newlines and every refused character class, a log line that never holds the
  typed text, platform isolation when a tool is missing, a list failure or timeout, foldable detection true/false/failure, orientation
  and posture reads, state read-back after an action, one writer keyed on the tool id, the 1 MiB/16 MiB caps, iOS screenshot directory
  cleanup and symlink refusal, a process-group kill on timeout, the installed version reads with a failed or unreadable answer staying
  absent, and the tool list's `checked_at` stamp through the real service.
- **Verified, with a local tarball listener and an injected Node check:** the tool rows for both platform and agent-device
  states, a good tarball unpacked under the versioned directory, a wrong SHA-512 refused before any write, `..`, symlink and
  outside-`package/` entries refused, the download, entry-count and unpacked-size caps, temporary-directory cleanup, the
  idempotent second install, one install at a time (`409 install_busy`), the Person refusals through the real service, and
  the audit row's version and outcome.
- **Verified for agent access:** the pure setting/install combiner (off, on and installed, on and missing with the install
  sentence, off and installed) and, through the real service, the default `false`/`null` state plus a real device's detail route
  still answering. The shim's file is `0700`, its environment names `ORBYN_AGENT_SHIM_DIR`, and the shipped script, run with `sh`
  against a local stand-in service and a fake `agent-device` on `PATH`, runs the fake CLI on an `once` answer, prints the person's
  words and exits 4 on `denied`, and exits 1 without a token; the real CLI is a fake in every case.
- **Not verified:** any real `adb` or emulator console call outside the 5 Dec 2026 Pixel Fold foldable/hinge checks (`print-states`/`print-state`, `hinge-angle0`, presets 0/130/180, `hinge` 90), any `xcrun simctl` call other than the device tools run above (parity
  H26), or the installed-version reads, on any platform. The remaining angles in the 1 to 179 bound (and whether Android reports `half_opened` at 130 on all devices) remain open. The
  command tables in `tools` and `versions` mark every argv as unverified, and the new pointer and typing rows were not run on a real
  adb. The pinned tarball was not downloaded by the tests (they serve a local one with a test digest), and no installed agent-device
  CLI was run.
- **Always on, no feature flag**, like the neighbouring preview and media routes; a client that reaches an older service still
  gets the `404` for which the web draws the disabled entry.

## Agent device access (H27)

The `agent-device` CLI is third-party. Orbyn gates the agent's use with a shim on PATH and this permission flow; it does not
inspect the shell's commands. The shim reads `ORBYN_AGENT_TOKEN_FILE`, `ORBYN_SERVICE_URL` and `ORBYN_THREAD_ID` from the engine's
environment, calls the two token routes, waits for an answer and only then runs the real CLI. The token itself is never in argv or
the environment: a run's own folder holds `agent-device-token` (`0600` in a `0700` folder on Unix), and the folder is removed when
the run ends.

| Route | Class | Does |
| --- | --- | --- |
| `POST /api/devices/agent-access/requests` | agent token | Opens one request for `{device, agent}` and returns `{id, status}`. The thread comes from the token, never the body. |
| `GET /api/devices/agent-access/requests/{id}` | agent token | Returns `{status, reply?}`: `waiting`, `once`, `thread` or `denied`; it long-polls for up to 60 s, then answers `waiting`. A denied request of the caller's own thread carries the person's words in `reply` on the first read only; later reads have none. |
| `POST /api/devices/agent-access/requests/{id}/answer` | Person | Answers `{decision: once \| thread \| deny, reply?}` and returns the new state. |
| `PUT /api/devices/agent-access/grant/paused` | Person | Body `{thread, device, paused}`: the person takes a device over from the agent that holds a grant for it (`paused: true`, the grant stays and the agent's next request is refused with `409 device_taken_over`, "The person is using this device. Wait for them to hand it back.") or hands it back. The grant in `GET /api/devices/agent-access` carries `paused`. It survives a restart (migration 99), a new answer resets it, and `404 not_found` answers a grant that does not exist. Audit rows `device.agent.pause` and `device.agent.resume`. |
| `DELETE /api/devices/agent-access/grant` | Person | Revokes one grant (`?thread=&device=`), a thread's grants (`?thread=`), or every grant. The device keeps running. |
| `PUT /api/devices/agent-access` | Person | The switch. `true` is still refused while H27 is not enabled; `false` is accepted and clears every grant and waiting request. |

The token routes are outside the service credential and read the distinct `x-orbyn-agent-token` header. The per-run MCP token is
the only value that opens them; the service token, a person key and a remote session cookie are all refused on them, and the agent
header opens no other route. A token whose run has ended, or a warm token with no active run, opens nothing: a request needs the
run's live row. A request also reads the switch and the H21 install at use time, not at token issue, so a stored grant never answers
while either is off or the CLI is not ready.

A grant covers one thread and one device. The request validates the device against the live list on every call, drops grants for
devices that are gone, and keeps the device's platform and name with the grant; a removed device whose id is reused by a new device
does not inherit the old permission. The lead path (Autopilot Full, through the existing Crew approval chain) is the only non-person
answerer and is recorded `by: lead` in the audit; the thread's Auto or Full Access permission mode never answers a device request.

### The shim

`agent_access::write_shim` writes `<run>/bin/agent-device` (mode `0700`, in an owner-only folder) at the
same time as the token file. `agent_access::env` puts that folder first on `PATH` and adds
`ORBYN_AGENT_SHIM_DIR`; the token file path, service origin and thread stay the three variables above.
The script is `crates/orbyn-core/src/agents/runtime/agent_device_shim.sh`, included with `include_str!`. The token
is read from its file and sent with `curl --config -` on stdin, so it never appears in argv.

The shim parses only the real CLI's `--device <name or id>` and `--device=<name or id>` flags; it does not parse
`--udid` or `--serial`, and passes the value through unchanged. The real CLI says a device name, the service
speaks Orbyn ids, so the service resolves the value against its live device list: an exact Orbyn id first,
else an exact match on the device name. No match is `device_not_found`; more than one is `device_ambiguous`
("More than one device has that name. Use its id."), never a guess. The request, the grant and the audit
carry the resolved id. The value may hold spaces, quotes and backslashes (real device names do); it is JSON-escaped into the request body and
never interpolated into a command. A control character or a value over 256 characters is refused before any request with exit 2. The agent name is `ORBYN_AGENT_NAME` when it is a
short safe display name, otherwise `agent`. A command without a device flag asks nothing and runs the
real CLI only for these read-only invocations: `help`, `--help`, `-h`, `--version`, `-V` and
`device status`. Every other command without a device flag exits 2 and says a device is needed.

With a device it POSTs `{"device": <id>, "agent": <name>}` to
`/api/devices/agent-access/requests` with `x-orbyn-agent-token` from the file. A `waiting` answer is
polled with `GET /api/devices/agent-access/requests/{id}`; the server long-polls each read for up to
60 s and the shim gives up after 10 minutes with exit 3. `once` and `thread` run the real CLI found by
searching `PATH` with the shim's own folder removed; a missing real CLI is refused. `denied` prints
the person's `reply` words on stderr, or a plain denial when there are none, and exits 4. Missing
setup (one of the three variables or the token file) exits 1. Any non-2xx answer, curl error,
malformed answer or malformed request id exits 5 with one fixed message, and the real CLI never starts.

The switch is still refused (`enable_agent_device_access` stays off, see below), so a request today
answers `403 agent_access_off` and the shim exits 5. The gate is built; access is not yet grantable.

**Only terminals Orbyn starts for the Claude, Codex and ACP engine paths are gated**: the Claude, Codex and ACP Rust drivers and the
ACP host receive the shim variables and put the shim's folder first on `PATH`. Orbyn terminals, the engine
console, Cursor, AG-UI and confined Crew workers are not gated, and they receive none of the shim variables. A person can still run
the real CLI by hand, and a process that finds the real binary bypasses the shim; this is a permission flow for agents Orbyn starts,
not a sandbox. The shim is POSIX `sh`, so this covers macOS and Linux; a Windows `cmd` or PowerShell shell does not run an
extensionless `sh` script and no `.cmd` shim is built, so Windows shells are not gated.

## Agent tools (groups 1 and 3)

Nine MCP tools let an agent ask about and drive this machine's devices. All are **effect** tools,
like the pull write tools: each call goes through the app approval gate on its own, so a person
allows or denies it, or the thread's permission mode or a rule answers; nothing is auto-approved.
The gate summary names the action and, for everything but the list, the one device it will touch,
so the confirmation says what will happen (for example "Power off device android:Pixel_8"). A Crew
worker is refused every one with the same words the pull write tools use. Each call the gate allows
writes one audit row **before** the device call it describes (architecture rule 6), named
`device.tool.<action>` (`list`, `screenshot`, `fold`, `unfold`, `rotate`, `button`, `hinge`,
`hinge_preset`, `power_off`), with the calling engine as actor, a fixed empty detail and the device
id as target: none for the list, the id when it is a short id with no path separator or control
character, and `-` otherwise, so a path can never reach the row. A call the gate denies writes the
gate's own deny row and no device row. The row never carries the answer, an image or a path.

| Tool | Arguments | Answers |
| --- | --- | --- |
| `orbyn_device_list` | none | The same list `GET /api/devices` answers, as JSON; gate summary "List the devices on this machine". |
| `orbyn_device_screenshot` | `device_id` | The same effect as `POST /api/devices/{id}/actions` with `{"type":"screenshot"}`, through the service's own `Devices::act`, so the id is matched against the list the service rebuilt and only the service's stored tool id reaches a process. The answer is the action route's own `{ok, device, image}`, the image as base64 PNG; gate summary "Take a screenshot of device <device_id>". An unknown id is the service's `device_not_found`. |
| `orbyn_device_fold` | `device_id` | The same effect as the action route's `{"type":"fold"}`: a booted foldable device folds to posture `closed`. Gate summary "Fold device <device_id>". |
| `orbyn_device_unfold` | `device_id` | `{"type":"unfold"}`: the posture becomes `opened`. Gate summary "Unfold device <device_id>". |
| `orbyn_device_rotate` | `device_id`, `value` | `{"type":"rotate","value":...}`, where `value` is `portrait`, `landscape_left`, `portrait_upside_down` or `landscape_right`; the service sends the value the caller chose and does not cycle. Gate summary "Rotate device <device_id> to <value>". |
| `orbyn_device_button` | `device_id`, `value` | `{"type":"button","value":...}`, where `value` is `home` on both platforms and `back` or `recents` on Android only. Gate summary "Press the <value> button on device <device_id>". |
| `orbyn_device_hinge` | `device_id`, `angle` | `{"type":"hinge","angle":...}`, where `angle` is a whole number from 1 to 179. Gate summary "Set the hinge angle of device <device_id> to <angle> degrees". |
| `orbyn_device_hinge_preset` | `device_id`, `preset` | `{"type":"hinge_preset","preset":...}`, where `preset` is `closed`, `half_open` or `open`; the service owns the angle (0, 130 and 180). Gate summary "Set the hinge preset of device <device_id> to <preset>". |
| `orbyn_device_power_off` | `device_id` | `{"type":"power_off"}`: the answer's device is read back as `shutdown`. Gate summary "Power off device <device_id>". |

Every action above goes through the service's own `Devices::act`, so the id is matched against the
list the service rebuilt, only the service's stored tool id reaches a process, and the answer is the
action route's own `{ok, device}` read back after the change. The `value`, `preset` and `angle`
arguments are checked against the fixed sets before the gate is asked, so an invalid action never
becomes an approval request. A wrong id, a shutdown device, a device that does not fold and an
unsupported platform action are the service's own codes and fixed copy: `device_not_found`,
`device_not_booted`, `not_foldable`, `action_unsupported`, and `tool_missing` when that platform's
tools are gone; a failing tool is `tool_failed`, `tool_timeout` or `tool_output_too_large`.

A screenshot over the tool's 192 KiB image cap is still taken and read back, but the answer leaves
the image out and says its size in `image_base64_bytes` and `note`; the reply itself is capped at
256 KiB, so a longer image would be cut mid-JSON. The audit row never carries either value.

The tools are listed only when this machine has at least one platform's tools, as the list decides
that (Android: `adb` and the emulator; iOS: `xcrun`). On a machine with none they are absent from
`tools/list` and a call is not found, like any unknown tool; the check is the service's own
`Devices::tools_available`, read once per process.

Group 2: `orbyn_device_open` is built (4 Dec 2026 ruling by the owner and the Lead, superseding the 2 Dec "skipped"
decision). It is an effect tool over `Devices::open`, which reads the list and then calls the same `Devices::start` the person-only
`POST /api/devices/{id}/start` route uses, outside the closed `DeviceActionType` enum. The REST route stays person-only; the agent
path is the per-call approval gate (summary `Start device <id>`), Crew workers refused, and one `device.tool.open` audit row (target
the device id, fixed empty detail) written before the call. It boots only a listed device whose state is `shutdown`; a `booted` or
`booting` device is answered as it is with no second boot, and any other state (`frozen`, `crashed`) is
`409 device_not_shutdown` ("Only a shut down device can be started."). The service's own `device_not_found`, `device_busy`,
`tool_missing` and `429 device_start_rate_limited` pass through. The answer is `{ok, device}`, the row read back. **Not run against a
real simulator or emulator.**

`orbyn_device_close` is deliberately not built: it would release a device from the thread's Device panel, and Orbyn has no
thread-scoped panel state on the service (open tabs and the last device are per-person web UI state), so there is nothing to release
and a tool answering ok would be fake. Revisit only if the service gains panel state.
`power_off` is built because the service already had the power-off action; it adds no new service
capability, though it is new gated agent authority: it goes through the same approval gate as the other
tools.
