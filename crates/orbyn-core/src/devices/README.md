# Devices

Local Android AVDs and iOS simulators, the actions each supports now, and one writer
per tool id. The contract is [docs/devices.md](../../../../docs/devices.md); 18 route paths
are exposed across `routes/devices.rs` (`/api/devices`, `/api/devices/tools`,
`/api/devices/tools/agent-device/install`, `/api/devices/agent-access`,
`/api/devices/{id}`, `.../actions`, `.../start`, `.../restart`, `.../shutdown`,
`.../tools`, `.../elements`, `.../push`) and `routes/agent_device.rs`
(`/api/devices/agent-access`, `.../grant`, `.../grant/paused`, `.../requests`,
`.../requests/{id}`, `.../requests/{id}/answer`).

| Module | Owns |
| --- | --- |
| `mod` | `Devices`: list, detail, action validation, the busy set, timeouts and fixed errors |
| `agent_access` | Agent-access state, setting and install combiner |
| `agent_requests` | Shim-facing agent-device requests behind the per-run token, answered by stored grants, the Autopilot lead path or a person |
| `agent_device` | Tool inspection and the one optional install: the pinned tarball, SHA-512 check, safe unpack and Node check |
| `android_start` | Person-triggered Android emulator start (`emulator -avd <name> -no-snapshot-save`) and restart (`adb emu kill`, wait, start) |
| `elements` | Android UI element tree (`adb exec-out uiautomator dump /dev/tty`), unverified against real `adb` |
| `emulator` | Owned Android emulator child tracking, sidecar pid/start-time verification, stop and crash state |
| `parse` | The tools' text and JSON: `adb devices`, AVDs, device-state names, `SurfaceOrientation`, `wm size`, simctl JSON and AVD `config.ini` |
| `start` | Start, restart and shutdown of iOS simulators (`simctl boot`/`shutdown`) and Android emulators (`android_start`), with the one-at-a-time guard |
| `state` | Android boot-completion polling (`sys.boot_completed`) and in-memory unresponsive tracking |
| `tool_settings` | Device tools drawer state, typed setting changes and iOS push (`tool_settings_table`), unverified against real tools |
| `tools` | The fixed argv table, including pixel-scaled tap/swipe and the per-run typing argv; no client text becomes a program, subcommand or flag |
| `versions` | The installed `adb`, `emulator` and `xcrun` versions: fixed version argv under the list timeout, and a regex-free parser that keeps only a version token |

The list is rebuilt from the tools on every read. A missing tool is a platform
status (`tool_missing`), never an error for the other platform; a failing or
timed-out list is `tool_failed` with fixed copy. Device ids are matched as a whole
against the list from the same call, and only the service's own stored tool id
reaches argv: an Android id is the AVD name, while its tool id is the booted
emulator serial (`emulator-5554`); an iOS tool id is the simulator UDID. One action
per tool id; a second is `device_busy`, except a tools write: it waits its turn (up to five seconds, in order), and a queued write makes the `frame` poll skip, so a person's press is never lost to it.

`frame` is the live screen's poll. It reuses the screenshot capture and argv and
answers the device row the call already listed, with no read-back, so one poll is
one list plus one capture. It is listed after `screenshot` on every booted device
of both platforms and is not an agent tool.

## Verified and not

Verified with fake tools (unit tests in `tests.rs`): every parser (including the
`wm size` override and physical lines), the argv for every action (including pixel
math in portrait and landscape, the `Override size:` preference, the text split on
spaces and newlines and every refused typing character class), platform isolation,
list failure and timeout, foldable detection true/false/failure, orientation and
posture reads, read-back after an action, a `frame` with one list read and no
read-back, every refusal (iOS tap, swipe and type text included), the 1 MiB/16 MiB
caps, iOS screenshot directory cleanup and symlink refusal, process-group timeout,
one writer, and the log-line builder, which has no field for typed text or
coordinates. The installed-version reads are covered there too: each tool's own
output names the version, and an unreadable or failed read keeps it absent. The
4 KiB body and Person-class checks are route-tested in
`crates/orbynd/tests/devices.rs`.

`agent_device` is verified with a local tarball listener and an injected Node check:
the tool rows, a good tarball, a wrong digest, refused `..`/symlink/outside entries,
the download, entry-count and unpacked caps, cleanup, idempotence and one install at
a time. No real registry download, npm script or installed CLI is tested.

`agent_access` is verified with the four setting/install pairs in its unit tests; the
default route answer and a real device's detail route are route-tested through the
service.

Not verified: any real `adb`, emulator console or `xcrun simctl` call, or the
`adb version`, `emulator -version` and `xcrun --version` reads, on any platform; the
`frame` capture was not run on a real adb or simulator either. Every
command is marked `UNVERIFIED` in `tools` and `versions` and listed in the contract. The hinge
preset angles (0, 130, 180) and the 1..179 bound are unverified, and whether
Android names 130 `half_opened` stays open; the service reports the tool's posture
name and never derives one from the angle. The `wm size` output shapes and the
`input tap`, `input swipe` and `input text` commands were not run against a real
adb (this Mac has none).

The crate's [group table](../../README.md#groups) lists every group.
