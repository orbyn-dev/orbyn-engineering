# Crew Run page (W11): what is built and what the reads still miss

Frames: `runpage-*` in [orbyn-designs](https://github.com/orbyn-dev/orbyn-designs) (`artifacts/engineer-designs.html`). Beta ruling: the page is generated on the person's
device; nothing is uploaded. Signed proof verification (`Verify`), read-only opening of saved snapshots when the live
task is absent (`runpage-other-device`), and the disabled `Share a link` tooltip (`Requires a hosted share link`) are
delivered; hosted `Share a link` itself stays `Planned` (`post-beta`).

## Built

| Piece | Where | Behaviour |
| --- | --- | --- |
| Static page and PR comment | `web/src/features/crew/runpage/runExport.ts` | Pure functions from one `FlowTaskDetail` and, when the service answers them, the task's `FlowRunPage` and `FlowTaskArtifacts` (for the local diff summary). HTML: one inline style, a `default-src 'none'` policy, no script, no link, no remote resource, every value escaped. Markdown: every punctuation mark, mention, issue reference, link and HTML escaped, at most 4000 characters, findings cut with an "and N more" line. |
| Redaction | `cleanText` in the same file | Control and bidi characters, key-shaped words, `key=value` pairs and any path on the person's machine are hidden before escaping; each text is capped. The run read's prompt, check command, proves line, branch and commit pass it again after the service's own redaction. |
| Run view | `runpage/RunPage.tsx` | Opened from the Flow task zoom ("Run page"). It reads `GET /api/crew/flow/tasks/{id}/run` through `useRunPage` and `GET /api/crew/flow/tasks/{id}/artifacts` through `useTaskArtifacts`; a 404 (an older service, or no run/artifacts read) keeps today's Flow-based Planned marks and marks `Diff` unavailable without error, and any other run read failure shows the existing error with Retry beside the Flow page rather than losing it. When the reads answer they fill the prompt (with the hidden and truncated notes), the worker's plan, each check's outcome, exit code, duration, command and proves, the not-verified lines, the commit and pull request number, branch and commit, and the local diff summary for export. A check's command and proves say "Withheld until the run finishes." until the task is final, never a blank or a made-up value. Save as file is a Blob and an anchor (object URL revoked after 1 s) with the "Download started" toast. Copy PR comment writes the Markdown once and shows a clipboard failure. One click, one action; neither action requests anything. |
| Run tab on a pull request | `pulls/detail/PullDetail.tsx`, `runpage/link.ts` | Drawn when the service's run link read names the Crew task whose run published this pull request (`GET /api/crew/flow/run-link`, `Core::crew_run_link`), and shown as `RunTab`. No link is no tab: a `404` (no Crew task made it, or a service older than the read), Crew Preview off, and any other failure all leave the tab out rather than draw an empty one, and the pull request page's own read is never affected. The client asks nothing while Preview is off, where every Crew route is absent and the browser logs the 404 (`useCrewFlag`). No match by branch or title. |
| The Crew run marker | `pulls/list/RunMark.tsx`, `pulls/model/usePullRuns.ts`, `pulls/detail/useRunTab.tsx` | Drawn from the same run link read, one pull request at a time: the marker leads the list row's metadata line and sits between the detail page's title and its sub line, as `pr-row-actions-hover`, `pr-detail-cards` and every other pull request frame draw it. The pull requests the read names are asked for once the rows are known, so a row it does not name keeps no marker rather than an empty one: a `404`, another device's ledger and a failed read all draw none. Crew Preview off asks no Crew route. The marker is a button, and the frame's tooltip is what it does: "Made by a crew. Opens its run page." Pressing it opens the run page of that run: in the detail page it selects the Run tab, and on a row it opens the pull request with the Run tab already selected, which the address names (`?run=1`) so the intent survives the shell's remount, and the promise holds without a screen of its own. The row's metadata line sits outside the title button, so the marker is a control of its own rather than a button inside a button; a tab asked for by name waits for the run link read and falls back to the Summary once that answer names no run or the read fails, the same as a tab nobody asked for. Every other way in still opens the page on the Summary. |
| The checks' order | `runPageModel` in `runExport.ts` | Frame `runpage-failed`: a check that failed or errored leads, then the rest in the read's own order, so a failed run never makes a reader scroll past a passing check to find the one that stopped it. A skipped check is neither a pass nor a break, the same rule the core's Flow cells use. The page, the saved file and the PR comment all draw that order. |
| The stale proof | `runpage/stale.ts`, `runpage/RunPage.tsx`, `pulls/detail/PullDetail.tsx` | Frame `runpage-stale`. The Run tab passes the pull request page's own current head (`head_sha` of its detail read) to the page; the run read carries the head the run published (`pull.head`). When both are hashes and neither is a prefix of the other, the page shows "This pull request has new commits since this run. The proof covers a41c9e2; the pull request is now at e7d03bb. The checks below are from the earlier commit." (short heads, seven characters), the checks' summary reads "Passed on a41c9e2" (or "Did not pass on …" for a failed run) in place of the count, and each check carries a "Stale" label. Equal heads, a missing head on either side or text that is not a hash show nothing, and a pull request whose publish recorded neither the address nor the head keeps today's Planned line. The page also shows the address (`pull.url`) and the published head as plain text, never a link. "Run the checks again" is the person's own proof on the new head (`POST /api/crew/tasks/{id}/prove-head`, no body, Crew Preview): it asks first, checks the pull request's current head out in an isolated checkout, runs the task's checks there and stores the result keyed to that head. The run read (`GET .../run`, still no process and no forge read) carries the stored `pull.proof` (head, `passed` or `failed`, time and the checks); the page compares the proof's head with the pull request's current head, and when they are the same commit (full or short) the banner clears, the checks read "Passed on e7d03bb" with the proof's checks and no "Stale" label. A proof that did not pass says so and keeps the button; a proof on an earlier head clears nothing for a newer one. States: running ("Running the checks on the pull request's latest commit. This can take up to 30 minutes."), passed, did not pass, no check could be run, and the service's own words for a refusal. Off when the task did not pass, while a re-run or live check is running, or from another device. |
| The saved-on-device line | `runPageMarkdown` in `runExport.ts`, `runpage/RunPage.tsx` | Frame `runpage-publish-menu`: once a file was saved, Copy PR comment ends with "Run page saved on this device", and never a path (a path would carry the person's name and folders into the pull request). Before a save the line is not there, and the saved file itself never carries it. |
| The 400 ms shape | `runpage/shape.tsx` | Frame `runpage-loading`: the tab opens at once and no page is drawn for the first 400 ms, so a quick read draws the page and never flashes a skeleton. Past that the page's own shape is drawn: the header, the line that does not change ("On this device. Nothing is uploaded."), four placeholder sections and the signed proof card saying "Checking…". No value, count or copy the page has not read is drawn, and no control it cannot answer. Both of the page's reads hold that shape, the task and its run read, so a quick task read beside a slow run read draws the shape rather than "No check result yet." over records it has not read. |
| Signed proof and Verify | `flow/run_verify.rs`, `store/crew_run_signatures.rs`, `runpage/SignedProof.tsx`, `runpage/RunPage.tsx` | Frame `runpage-verify`: when a work task ends with a final `CrewResult`, the core signs a canonical SHA-256 digest of the task's brief, final result, commit and cited evidence ids with this device's Ed25519 key (`<data_dir>/crew-signing.key`, protected from workers) and stores the signature in `crew_run_signatures` (migration 106). Pressing `Verify` calls `POST /api/crew/flow/runs/{id}/verify` (Local, behind `local_only` and Crew Preview; read-only, never blocks reading the page) and shows green `"Verified · signed at {time}"` when the signature and every content-addressed object hash match, red `"Proof does not match"` when any signature or hash fails, or muted `"Not signed on this device"` when no local signature exists or the signing key belongs to another device. |
| Opening a saved snapshot on another device | `runpage/RunTab.tsx`, `runpage/RunPage.tsx` | Frame `runpage-other-device`: when a saved snapshot is opened with no `task_id` or when the live task is absent (`404`) on this device, `RunPage` and `RunTab` render the read-only saved snapshot without showing an error alert, show the muted banner `"Opened from a saved file · live task not on this device"`, and disable live-task actions (`Verify`, `Run the checks again`) with `"Live task not on this device"`. |
| Proof from Crew on PR Summary | `runpage/ProofFromCrewCard.tsx`, `pulls/detail/PullDetail.tsx` | `#2984` (`proof-pr`): renders the compact Proof from Crew summary card on the pull request Summary tab (`PullDetail.tsx`), surfacing verified checks, reviewer lanes, and `Verify` status over `useRunVerify` and `useRunPage`. |
| Add persistent check from closed report | `runpage/AddCheckDialog.tsx`, `crew/task_checks.rs` | `#2985` (`report-add-check`): lets a person add a persistent check definition on a closed task report via `POST /api/crew/tasks/{id}/checks` (Person route, `STATE_CHANGING`), storing `crew_task_checks` (`added_checks` on `FlowRunPage`) and writing `crew.task.add_check` without modifying `crew_answer_keys`, `crew_evidence`, or `.orbyn/crew.json`. |

Plan (frame `runpage-plan-long`): the Brief section's Plan shows the first eight steps of the worker's own plan, each with
its engine and state, and, for a plan of nine or more steps, one button "Show all N steps" (N the real count, at most the
service's 30) that reveals the rest in the same list and becomes "Show fewer steps". A plan the engine did not report says
"No plan was reported." The saved HTML page, the Markdown PR comment and the section chooser (`PublishDialog`, frames
`runpage-publish-menu` and `runpage-publish-preview`) carry `Plan`: enabled and on by default when the run has steps,
showing the step count in Preview, and disabled with "No plan was reported." (and listed under Not included) when none were
reported. `PublishDialog` and the exports also carry `Diff`: fed from `GET /api/crew/flow/tasks/{id}/artifacts` (`diff`),
enabled and on by default when the task's checkout has changed files (showing the file count in Preview and the sanitized
file list and line counts in HTML and Markdown exports), and disabled with the reason when the diff is empty or unavailable
(no checkout, no base commit, unreadable, or absent).

Planned and shown as such (`post-beta`): hosted `Share a link` (disabled with tooltip `"Requires a hosted share link"` when no hosted share link is configured).

## Local JSON report

The [version 1 schema](crew/run-page.schema.json) describes a snapshot of the task.
`runPageJson` uses the cleaned Run page model and the same section choices as HTML.
The prompt starts off. Omitted sections were excluded. A selected section with
`null` has no recorded data. The report carries the limits under `notVerified`
even when the check details are excluded.

`outcome` describes the recorded task. A different known current revision makes
a passing result historical. Missing or conflicting checks require review.
The task commit, published head, proof head and current pull request head are
separate. Unknown revisions stay null. Export never runs a check or verifies
a signature. The worker protocol uses a different report schema.

## The read (built)

`GET /api/crew/flow/tasks/{id}/run` (`Core::crew_flow_run`) answers one work task's page. A Local read behind Crew Preview
like every Crew route, listed in `orbyn_core::crew::changes::READS`: no store write, no process, no file. A Local route
needs only the service token, so a worker that can read `service.json` can call it. That is why its check text is withheld
until the task is final.

A check's command and its `proves` line are the answer key's own words. Until the task is final (`passed`, `stopped` or
`cancelled`; the same `is_final` rule the Flow task read uses, H1), the page shows each check's row (outcome, exit code,
duration, commit and count) with an empty `label` and `proves`, no not-verified lines and no repro text. Once the task is
final, the row names the command and what it proves, unless that text is the key of another task of the same crew that is
not final: a finished task's page never shows a running sibling's key. The key's id and its expectations are never in it.

The checks are the task's latest verification round: the newest checks gate of the build now under way (the latest fix
when it has one, else the task), or a result that names a newer round, and only the evidence that round cites. A retry
shows the newest round only. Repro and finding evidence is not a check on the page, whether the review wrote it under the
task or a fix ran it as part of its key.

The round's `CrewResult`, when it wrote one, supplies the page's commit and not-verified lines too, so after a fix
round the checks, commit and not-verified text are the fix's, not the original task's. At most 50 checks and 20
not-verified lines are shown; the newest checks are kept, and a cut sets `truncated`.

Every other text passes the core's own redaction first: the crew's answer keys are withheld, then the secret scan of every
built-in format, then the person's patterns; a text that still holds the key is replaced, never shown. The web cleans it
again.

Web: the page shows each check's row from the read. While the task is not final the service sends `label` and `proves` empty; the page
says "Withheld until the run finishes." in their place and treats `finished` as the signal itself, so an older service that still sent a
running check's text is not drawn as final. A final task's empty string becomes "Not recorded.", never a blank.

| Field | Shape | Cap | State |
| --- | --- | --- | --- |
| Prompt | `{ text, hidden, truncated }`: the brief's outcome as redacted, `hidden` when a value was hidden | 2000 characters | Built |
| Checks | list of `{ label, outcome, exit_code, duration_ms, proves, commit, kind?, limit? }`, `label` the command as written in the check and empty until the task is final, not a full environment; `kind` is `preview`, `accessibility_audit`, `performance_budget`, `visual_compare` or `screenshot_only` for a page check (read from its label, so only once the task is final, and never for a row with an exit code) and `limit` is the sentence a skipped page check recorded; a page check that observed the page also carries `page`, a capped detail stored in its Evidence (at most 4096 bytes, counts, ids and whole numbers only, URLs cut to origin and path, texts redacted): preview `{status, console_errors, first_errors}` (first 3), accessibility `{violations, minor, moderate, serious, critical, rules}` (fixed rule ids), performance `{metric, measured, limit, unit}` (whole numbers; a timing limit includes its noise margin) and visual `{differing_pixels, total_pixels, limit_ppm, baseline?}` (the baseline artifact is not named yet); a check that could not observe the page, a skipped one and evidence stored before this carry none, and it is shown only once the task is final | 50 checks, 200 characters per text | Built |
| Not verified | `CrewResult.not_verified`, empty until the task is final | 20 lines, 200 characters | Built |
| Commit | the commit the same round's checks ran on | one hash | Built |
| Pull request | `{ number, branch, commit, url?, head? }`: the forge's number from the task's forge intent, and the branch and commit the run published; the forge intent's source when the run named no branch. `url` is the address the forge answered when the pull request was created, kept on the intent (`pull_url`, beside `pull`; the intent is a JSON body, so no migration, and an intent saved earlier reads as none). It is a plain `http(s)` address of at most 300 characters with no space or control character, else not recorded, and it passes the ordinary scrub. `head` is the intent's `candidate`, the commit pushed to the pull request's branch, and is read only once the forge numbered the pull request. A pull request found on the forge's list after an interrupted publish has a number and a head but no `url` | one per task | Built |
| Plan | list of `{ step, engine, status }`: the worker's own last plan. The agent drivers turn an engine's plan or todo list (Claude's `TodoWrite` and task tools, Codex's `turn/plan/updated`, ACP's plan) into a `plan` activity, which the run's event pump already stores with the worker thread's events; the read takes the newest one (`Store::crew_worker_last_plan`) and the engine of the run that reported it. Each step passes the core's redaction and is cut at the cap; a step with no words is dropped; `status` is `pending`, `running` or `completed`. Absent when the engine reported no plan or no steps (the page then says "No plan was reported."): nothing is invented, and a task with no worker yet has none | 30 steps, 200 characters each | Built |
| Pull request's current head | not in this read: the read starts no process and asks no forge. The web takes it from the pull request page's own detail read (`head_sha`) | one hash | Built (web) |

Rules: reads only, behind Crew Preview like every Crew route; the core redacts, the web never trusts it (it cleans again).
`web/e2e/real/run-page.spec.ts` exercises reading real `plan` steps from `GET /api/crew/flow/tasks/{id}/run` and a real
`diff` from `GET /api/crew/flow/tasks/{id}/artifacts` and toggling `Plan` and `Diff` in the save-or-copy chooser and preview
against a real `orbynd` (fake Claude worker on macOS); the remaining Run page flows (stale proof, pull request Run tab, host
save dialog) are covered by component and unit tests against fixtures and the mock.

## The run link (built)

`GET /api/crew/flow/run-link?project={id}&number={n}` (`Core::crew_run_link`) answers the Crew task whose run published one
pull request, which is what the pull request page's Run tab opens (`FlowRunLink { task }`). It is a Local read behind Crew
Preview and listed in `orbyn_core::crew::changes::READS`: no store write, no process, no file.

Only a task's own forge intent links it: the intent records the repository it published in and the number the forge gave the
pull request, and the read requires both. The repository is the project's own folder (a `MergeTarget` is built from
`projects.path`), so another repository of a multi-repository project publishing the same number never links, and no branch
name or title is ever compared. An intent the forge never numbered, a number nothing published, and a project the service
does not know all answer `404 not_found`, which the web reads as no tab. A missing `project` or `number` is `400
invalid_input`.

The web asks only while Crew Preview is on, where a Crew route would otherwise answer 404 (`useCrewFlag`); any other failure
than a 404 is reported to its caller and draws no tab either, so the pull request page's own read is never affected.

## Saving the page: host commands (built, host and web)

Built (host and web): Save as file, Show in folder, the error line and the section chooser (`PublishDialog`, frames
`runpage-publish-menu`, `runpage-publish-preview`, `runpage-published`, `runpage-publish-error`). The page builds the HTML text;
the shell shows the system save dialog and writes it. Only the product document's main window may call either command, and a
page reaches a save dialog or the file manager through these two commands only (no dialog or opener capability is granted).

`save_run_page` takes `{ name: string, contents: string }`:

- The dialog is titled "Save run page", filters to HTML, pre-fills nothing but a plain suggested file name made from
  `name` (separators, `..`, control characters and Windows-reserved characters removed, at most 100 characters, `.html`
  forced; an empty name becomes `run-page.html`), and remembers the last folder.
- Answers `"<chosen absolute path>"` once the file is written, or `null` when the person cancelled (nothing written).
  A path chosen without an extension gets `.html`.
- `contents` is UTF-8 text of at most 8 MiB (8388608 bytes), else `too_large` before any dialog opens.
- The write goes to a temporary file beside the target and is renamed into place, so a failure leaves any older file as it
  was and no partial file.
- A failure rejects with `{ "code": "forbidden" | "unavailable" | "too_large" | "write_failed", "reason": string }`.
  `forbidden`: not the product main window. `unavailable`: the dialog could not open. `write_failed`: `reason` is the
  operating system's text (for example `Permission denied (os error 13)`), one line, at most 200 characters, with the
  chosen path, its folder and the file name replaced by `…`, so no username or folder leaks; the page already knows the path
  it chose. Reasons for the other codes are fixed English sentences.

`reveal_saved_run_page` takes `{ path: string }` and answers `null` after showing the file in Finder, Explorer or the
file manager. Only a path this process returned from `save_run_page` (the last 16) is accepted. It rejects with one of the
bare strings `"forbidden"`, `"unknown_path"` (never saved by this process, or evicted), `"missing"` (the file is gone) or
`"unavailable"` (the file manager did not open). The page can never reveal a path it names itself.

The save dialog and the file-manager reveal cannot run in unit tests; the name, size cap, error shape, path allowlist and
atomic write are unit-tested in `desktop/src-tauri/src/run_page_save.rs`, and the dialog and reveal need a by-hand try in a built app.

## Not built yet

The page now uses the read for the prompt, each check (outcome, exit code, duration and, once final, command and proves),
the not-verified lines, the commit and the pull request number, branch and commit. The list below is what it still does not
have.

- The plan is the engine's own report: an engine that sends no plan or todo list (a plain chat engine) has none, and the
  page does not make one from the brief. It is the last plan reported, so a plan the worker rewrote shows its newest form,
  not its history.
- The stale proof (`runpage-stale`) is built for pull requests published after this change. An older one has no address
  to show and the page keeps the Planned line; its head is read from the intent (`candidate`), so it can still say stale.
  "Run the checks again" is built (see the row above). Its limits: the checkout holds tracked files only, so a check that needs
  installed packages or build output fails there (never a false pass); a manual check keeps the person's earlier answer; the
  saved page and the PR comment do not show the proof; a proof does not authorise a merge on the new head (the merge still
  pins the published commit).
- The section chooser (`PublishDialog`, frames `runpage-publish-menu` and `runpage-publish-preview`) is built for Result
  (locked on), Plan (enabled when `plan` steps exist, disabled with "No plan was reported." otherwise), Route, Checks, Findings,
  Diff (enabled when `artifacts.diff` has changed files, disabled with the absent/empty reason otherwise), Prompt (off by default;
  disabled when no prompt was saved) and Secrets hidden (locked on). No read carries the route's own per-task table (which
  engine did what, and why), so Route still shows the single summary line; hosted `Share a link` remains disabled with tooltip
  `"Requires a hosted share link"` and marked `Planned` (`post-beta`) when no hosted share link is configured.
