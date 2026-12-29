# Point and Chat contract

Point and Chat requires the macOS 14+ desktop app and Screen Recording permission. Windows capture is disabled pending device testing. Linux and browser capture are unavailable. The plugin ID remains `snap_shot` and commands and preferences use `snapshot_`.

| Start here | Where the selection goes |
| --- | --- |
| File → Point and Chat, the menu bar or Option+Space | A private panel. Check the destination, then **Send** a question or **Add to draft** in an existing Solo or Crew conversation. |
| Composer → Point and Chat | A local attachment in that draft. Inspect or remove it before sending. |
| Setup → Test capture | A disposable preview, even with a composer open. Retry, Discard or closing setup releases it. |

## Signed Mac draft and cancellation check (#5925)

Use a disposable macOS account with no real conversations and a synthetic test window. Use the same signed app bundle and build for both launch paths. Do not reset privacy settings, approve a permission prompt, use a microphone or submit a message. If Screen Recording is unavailable, record the picker check as blocked.

1. Verify the signature and check for a nonempty `NSSpeechRecognitionUsageDescription` in the built app’s `Contents/Info.plist`. Quit the app between trials so an existing process cannot handle the next launch.
2. Launch from Finder. Repeat separately by starting the same bundle’s executable directly as a child of the QA host. Record the launcher and responsible bundle for each trial.
3. Type and paste synthetic text into a draft. Exercise IME composition, then open Point and Chat and cancel with Escape. Repeat with a synthetic selection and discard the question. Confirm the window stays open, the draft survives and no speech request occurs.
4. If a speech prompt or termination occurs, stop that trial. In local macOS diagnostics distinguish the requesting process from the responsible bundle. Check the latter’s usage description as well. Trace whether the availability check or a recording start was reached. Keep raw reports private.
5. Record each launch path separately with macOS version, build, trial count, last action, app survival and whether speech access was requested. Report unavailable evidence as unknown.

## Select and review

Click a window, drag around an area or press Escape to cancel. For a control, release Option after the shortcut, then hold Option and click the highlighted element. This needs Accessibility permission. If a safe element is unavailable, drag an area or release Option for window selection. A protected click can leave the picker open. Choose another target or cancel.

Open a panel thumbnail to review the image and any text, **Remove text**, **Replace** or **Remove**. Use **Add another** to pick more. Command-click toggles a matching selection in the panel. The panel accepts up to five images, each at most 10 MiB and together at most 25 MiB. For an oversized image, select a smaller area or remove another selection.

The interactive picker times out after 120 seconds. The panel gives the shell 125 seconds to report a result. The panel starts a five-minute timer with the first selection and warns with one minute left. Adding more images does not extend the deadline. Retake expired selections. A screen lock, service restart or service outage expires the panel session. Expiry cannot recall a sent message.

## Check who will receive it

Choose a new Solo chat, an existing Solo conversation, a shared Crew channel or an available direct bot. Review the project, audience and queue notice. **Send** requires a question. Enter sends and Shift+Enter adds a line. **Add to draft** transfers the question and selections for further editing without uploading.

Orbyn checks the saved conversation mode again before delivery. With Crew preview enabled, an existing conversation needs an explicit Solo or Team mode. If unset, remove the capture and send a text-only message in the intended mode while idle, then retake. If verification fails or the audience changes, reopen the picker and check the destination. With Crew preview off, an explicitly empty mode can use Solo.

A busy conversation can queue the message. A direct bot can also return **Queued**. Open the destination to follow progress or handle approvals. If delivery is unconfirmed, check the conversation before sending again. **Retry** checks the same message when available.

If the panel cannot open, Orbyn can offer **Add to draft** for a verified existing Solo or Crew destination for up to one minute within the original deadline. This transfers only the selections to the named draft. Otherwise use **Retake**. If submission already started, check the conversation first.

Source: T3 Code at `9168ca73d` (MIT), ideas and field names only, no code copied: `apps/desktop/src/snapShot/` (`DesktopSnapShot.ts`, `MacSnapShot.ts`, `SnapShotAccessibility.ts`), `packages/contracts/src/ipc.ts` (`DesktopSnapShotState`, `DesktopPendingSnapShot`, `DesktopSnapShotEvent`), `chatAttachment.ts` (`SnapShotSource`) and the client settings in `settings.ts`.

## Privacy

- Only a user action starts a capture. The shell accepts requests from its own main page. Turning off Point and Chat unregisters the shortcut.
- Orbyn windows and built-in password manager exclusions are protected. Add more app IDs in settings. A rejected region never falls back to a whole window.
- Whole-window captures can include accessible text only with the opt-in setting and Accessibility permission. Area and control crops are image-only. Review the pixels, app name, window title and any text before sending. Removing text leaves visible pixels intact.
- The shell holds at most five pending PNGs in memory for up to five minutes each. Taking or discarding a capture removes it from that store. Drafts and the panel have separate lifetimes. The shell does not copy images to the clipboard, write temporary files or upload them.

## Settings (K49)

Configure Point and Chat in Plugins or follow Settings → Permissions & Safety → Screen Recording. The client calls `snapshot_configure` at startup and whenever preferences change.

| Setting | Type | Default |
| --- | --- | --- |
| `snapshot_enabled` | bool | `true` |
| `snapshot_shortcut` | `{kind: "chord", key: string, mod: bool, shift: bool, alt: bool, ctrl: bool}` (at least one modifier) | `{chord, key: " ", alt}` (Option+Space on macOS) |
| `snapshot_include_accessibility` | bool | `false` (whole windows only) |
| `snapshot_play_sound` | bool | `true` |
| `snapshot_sound` | `soft-pop` or `camera-shutter` | `soft-pop` |
| `snapshot_flash` | bool | `true` |
| `snapshot_animations` | bool | `true` (reduced motion turns it off whatever this says) |
| `snapshot_excluded_apps` | string[] of app ids, max 64, each max 255 | `[]` (added to the built-in list) |

`both-shift-keys` and `modifier-pair` shortcuts are not part of the beta shape and are not wired yet: `snapshot_configure` takes the chord only, and a native key tap needs its own grant (Input Monitoring on macOS) and the security review (row 36) first.

## Shell commands (Tauri)

Only the main page can call these commands.

| Command | Takes | Answers |
| --- | --- | --- |
| `snapshot_state` | none | `SnapShotState` |
| `snapshot_configure` | the settings above | `SnapShotState` |
| `snapshot_capture` | none | `{id}` followed by progress events |
| `snapshot_take` | `{id}` | `{id, name, mime_type: "image/png", size_bytes, source, selection?, png_base64}` once. The shell then releases the capture. `not_found` after that or after the 5 minutes. |
| `snapshot_discard` | `{id}` | `null` |
| `snapshot_setup` | `{action}`: `allow_screen_recording`, `allow_accessibility`, `test_capture`, `retry_shortcut` | `SnapShotState` |

**Allow Screen Recording** checks the grant, requests it if needed and can open System Settings. Requests are throttled to one every two seconds. Restart Orbyn after allowing. Accessibility is checked read-only. Grant it in System Settings or turn off accessible text. If the shortcut conflicts, change it in Plugins or use the File menu.

The optional `selection` contains local Quartz coordinates, dimensions, a toggle flag and a matching key. It stays local for panel placement and selection matching. The service never receives this field.

`SnapShotState`:

| Field | Type | Notes |
| --- | --- | --- |
| `supported` | bool | false below macOS 14, on Windows, on Linux and in a build without capture; capture is unavailable |
| `platform` | `macos` or `windows` | the Linux stub answers `linux` and `supported: false`, so the page hides it |
| `enabled` | bool | echo of the setting |
| `shortcut_registered` | bool | false when another app owns the chord |
| `shortcut_message` | string or null | plain reason: "Another app uses Option+Space." |
| `permissions` | `{screen_recording: bool, accessibility: bool}` | read without prompting; the shell never prompts or opens System Settings for this |
| `needs_setup` | `screen_recording`, `accessibility`, or null | what blocks the next capture, if anything; `accessibility` appears only when the setting asks for text and the Accessibility grant is missing |
| `message` | string or null | |

The shell emits events to the main window. `snapshot://requested` asks the page to start. Match `started`, `ready`, `cancelled`, `excluded` and `failed` under the same prefix by capture ID. Take a ready capture once. Discard cancels pending work or removes an already completed capture. `snapshot://state_changed` refreshes configuration and `snapshot://locked` expires the panel.

Failures carry `{id, reason, message?}`. Reasons include `permission`, `no_window`, `too_large`, `capture_error`, `timeout` (10 seconds for non-interactive capture), `region_empty`, `region_unverified`, `region_display`, `region_capture` and `region_crop`.

## What the page sends to the service

On explicit **Send**, the page uses its own session and the standard image upload route `POST /api/threads/{id}/attachments?name=`. It then records the reviewed source.

`PUT /api/attachments/{id}/source` requires Person access. The body contains `{kind: "snap_shot", captured_at, app_name, window_title, app_id?, accessible_text?}`. Character limits are 255 for app name and ID, 1,000 for title and 32,000 for text. The service rejects unavailable or sent attachments, oversized sources and non-images. The source is returned with the attachment and deleted with it.

The engine receives the image and any included window text marked as untrusted data and passed through agent redaction. The `snapshot.attached` audit entry records the app name and sizes, omitting the title and text.

## Security review rows

Added as row 36 of the security review queue. It covers:

- Screen capture and the Screen Recording grant: what a capture can include (every visible window area), the exclusion list, memory-only handling, the 5-pending cap.
- Accessibility text: opt-in, size bound, untrusted-data heading, redaction before the engine.
- Global shortcut registration: the plugin used, that the chord only raises the same flow as the button, and that a capture cannot start from a page other than the shell's own.
- `snapshot_*` commands only in the main capability.

## Rulings (lead, 2026-11-22)

1. **Shortcut mechanism:** the official `tauri-plugin-global-shortcut`, pinned to an exact version, with its capability scoped to the one chord from `snapshot_shortcut` (no wildcard registration, no other shortcut). No native code of our own for the shortcut. It is row 36 of the security review queue.
2. **Accessible text stays off by default** (`snapshot_include_accessibility: false`): it can capture text from other apps, so the privacy cost is too high for a default. This differs from T3, which defaults it on; the difference is noted in [parity](parity.md) at H33.
3. **Default chord** is `Option+Space` on macOS, changeable in Plugins → Point and Chat.
4. **Both-Shift and modifier-pair shortcuts** come after the beta.
