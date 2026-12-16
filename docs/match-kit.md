# Match kit

A pull request that changes `web/` names the screens it built, and a bot posts their screenshots. For development only: it draws **our** app on its
dev-only mock data (fake data, no account, no network), never the design frames. The open-source design frames and briefs live in
[orbyn-designs](https://github.com/orbyn-dev/orbyn-designs) (and the public product-line docs hub is [orbyn-doc](https://github.com/orbyn-dev/orbyn-doc)), so
comparing with a design stays a local task against that checkout.

## Engineering workspace · Pass 617

`chat-empty`, `chat-history`, `chat-approval`, `narrow-chat`, `preferences`, `preferences-chat`, `inbox`, `crew-team`, `work-reviews`, `work-issues`, `work-scheduled`, `code-empty`, `account`, `first-run`, `archive`.

## Name your frames

Put one line in the pull request description (the template has it):

```
Frames built: pr-list-failed, pr-detail-running @ v56
```

The ids are screens from the list below; `@ v56` is the version of the designs they were built to. A pull request that draws nothing says
`Frames built: none` and gets no comment. A missing or empty line gets a comment asking for it. Nothing is blocked either way.

An exact artifact source revision is also accepted: `Frames built: flow-offline @ git:a582a9ba4fb950d4024ac50541a63e9c01f7669a`.
Use the actual full Git object id from [orbyn-designs](https://github.com/orbyn-dev/orbyn-designs); no numbered published version is implied.

## What it does

`.github/workflows/ui-preview.yml` runs for a same-repository pull request that changes `web/` (a fork's is skipped: no `pull_request_target`, no
secrets, every action pinned by commit). It starts the dev server (`vite`, which serves `web/mock`) on a free port, opens each named screen with
Playwright at 1400x760 in Light, Dark and Dim, publishes the images to the `pr-previews` branch (one folder per pull request, linked with
`?raw=true`, removed when it closes by `ui-preview-cleanup.yml`) and posts one sticky comment: Light first, Dark and Dim folded, at most 12
frames, with a link to the run, which keeps every image for 14 days. A render that fails says so in the comment. It is informational, not a
required check, and the workflow is disabled on GitHub at the moment (#2186), so nothing is posted until it is enabled again.

Locally, from `web/` after `npm ci` (Playwright needs a browser: `npx playwright install chromium`, or point `PLAYWRIGHT_BROWSERS_PATH` at one):

```bash
printf 'Frames built: pr-list-failed, shell-home @ v56\n' > /tmp/body.md
node tools/pr-preview/render.mjs --body /tmp/body.md --out /tmp/preview
```

Images are written to `/tmp/preview/images/<frame>/<theme>.png` and the comment to `/tmp/preview/comment.md`. Never commit images.

## The screens

`web/tools/pr-preview/catalog.mjs` is the list: each id says which route to open, which mock scenario to use (`web/mock/api.ts`), what to hold
or fail on the network, and what to click first. Use the design's frame id for a screen that has one.

**Session and activity.** `eng2-activity`, `eng2-activity-outcome`, `eng2-activity-failure`, `eng2-session`, `eng2-session-narrow`, `eng2-plan-attach`, `eng2-plan-active`, `eng2-plan-draft`, `eng2-plan-dependencies`, `eng2-plan-continue`, `eng2-plan-revise`, `eng2-plan-detach`, `eng2-plan-compare`, `eng2-project-overview`, `eng2-quick-jump`, `eng2-step-search`, `eng2-crew-activity`, `eng2-run-diagram`, `eng2-run-decisions`, `eng2-turn-skills`, `eng2-skill-loaded`, `eng2-save-memory`, `eng2-plan-receipt`, `eng2-run-gate`

The invoice example opens the real Activity tab, Session dialog and folder menu. The session preview starts unattached. The narrow preview shows the saved checklist at 375 px. Both comparison revisions belong to the same thread. The Crew example shows two reports for one assignment and an unavailable channel. These scenarios use the development mock only.

The `eng2-crew-handoff` frame shows how to review an updated step without
retyping a Crew brief. The browser scenario in `plan-handoff-recovery.spec.ts`
opens a conflicting revision at compact and desktop widths. Confirm the step,
acceptance check and constraints before submitting again.

The `eng2-plan-conflict` frame uses two desktop windows in the real-service
`session-continuity.spec.ts` test. Save competing titles and separate Markdown
and constraint edits. Open **Review combined draft**, choose a title, resize the
window and confirm the preview before saving. A second conflict must preserve
the reviewed draft. This scenario needs two writers and runs outside the mock catalog.

**Resume and triage.** `eng2-pr-list`, `eng2-pr-detail`, `eng2-issues`, `eng2-investigation`, `eng2-settings`, `eng2-settings-search`, `eng2-crew`, `eng2-bot-motion`, `eng2-states` (offline example)

**Watch this step (Engineer designs, Pass 613).** `crew-step-watch-setup`, `crew-step-watch-checks-only`, `crew-step-watch-conflict`, `crew-step-watch-error`, `crew-step-watch-waiting`, `crew-step-watch-pending`, `crew-step-watch-paused`, `crew-step-watch-failed`, `crew-step-watch-blocked`, `crew-step-watch-assigned`, `crew-step-watch-handoff`, `crew-step-watch-recovered`, `crew-step-watch-stale`, `crew-step-watch-limited`, `crew-step-watch-offline`, `crew-step-watch-degraded`, `crew-step-watch-revoked`, `crew-step-watch-superseded`, `crew-step-watch-closed`, `crew-step-watch-stopped`, `crew-step-watch-activity`, `crew-step-watch-narrow`, `crew-step-watch-secondary`

**The shell.** `shell-home`, `shell-new-thread`, `shell-ledger`, `shell-thread-row-actions`, `shell-project-controls`, `update-sources`

**The engine picker.** `engine-picker-closed`, `engine-picker-new-thread`, `engine-picker-crew-tiers`, `engine-picker-crew-tiers-narrow`

**Unmanaged threads.** `unmanaged-thread-open`, `unmanaged-thread-open-narrow`, `unmanaged-thread-first-run`, `unmanaged-thread-first-run-narrow` (the mock's Kiro, a `managed: false` non-Cursor engine; the notice and labels only, because the non-Cursor mode refusal is planned until the service sends it)

**Pull requests, the list and its states.** `pr-row-variants`, `pr-row-pending`, `pr-row-pending-failed`, `pr-list-none`, `pr-list-loading`, `pr-list-error`, `pr-list-signedout`, `pr-list-offline`, `pr-list-draft`, `pr-list-filtered`, `pr-list-narrow-900`, `pr-list-narrow-800`, `pr-list-narrow-700`, `pr-list-narrow-640`, `pr-list-narrow-580`, `pr-tb-filter-waiting`, `pr-tb-filter-failed`, `pr-tb-filter-rate-limited`, `pr-tb-filter-still-limited`, `pr-row-tooltips`, `pr-row-actions-hover`

**The command palette.** `palette-prs-unreadable` (Engineer designs v195): the Pull requests read in the palette fails, so the note under the group's heading draws the alert triangle, the words and Retry.

**Pull requests, the toolbar.** `pr-tb-default`, `pr-tb-search`, `pr-tb-filters`, `pr-tb-chips`, `pr-tb-sort`, `pr-tb-project`, `pr-tb-refreshing`, `pr-tb-loading`, `pr-tb-empty`, `pr-tb-author`, `pr-tb-author-none`, `pr-tb-narrow`, `pr-tb-phone`

**Pull requests, one page and its states.** `pr-detail-running`, `pr-detail-failed`, `pr-detail-review`, `pr-detail-changes`, `pr-detail-approved`, `pr-detail-conflict`, `pr-detail-merged`, `pr-detail-closed`, `pr-detail-draft`, `pr-detail-conversation`, `pr-detail-files`, `pr-detail-checks`, `pr-detail-merge-menu`, `pr-detail-loading`, `pr-detail-error`, `pr-detail-error-uncached`, `pr-detail-menu`, `pr-detail-merge-dialog`, `pr-detail-merge-dialog-credits-readonly`, `pr-detail-merge-dialog-credits-readonly-on`, `pr-detail-merge-dialog-auto`, `pr-detail-merge-dialog-rebase`, `pr-detail-merge-dialog-busy`, `pr-detail-merge-dialog-error`, `pr-list-merge-dialog`, `pr-detail-signedout`, `pr-detail-offline`, `pr-detail-filtered`, `pr-review-open`, `pr-review-filled`, `pr-review-busy`, `pr-review-done`, `pr-review-error`, `pr-review-own`

**Threads.** `thread-approval`, `thread-done`, `thread-failed`, `thread-interrupted`, `thread-empty`, `thread-tools`, `thread-tools-live`, `summary-work-group`, `summary-outcomes`, `thread-details`, `details-popover`, `thread-run-no-reply`, `thread-run-session-lost`, `thread-background-stopped`, `thread-background-stopped-many`, `thread-background-stopped-narrow`

**Transcripts.** `transcript-export-menu`, `transcript-export-menu-sidebar`, `transcript-export-exporting`, `transcript-export-saved`, `transcript-export-failed`, `transcript-import-project-menu`, `transcript-import-drop`, `transcript-import-reading`, `transcript-import-preview`, `transcript-import-preview-dropped`, `transcript-import-importing`, `transcript-import-engine-menu`, `transcript-import-preview-no-engine`, `transcript-import-error-too-large`, `transcript-import-error-too-new`, `transcript-import-error-unreadable`, `transcript-import-error-key-missing`, `transcript-imported-thread`

**The side panel.** `panel-empty`, `panel-launcher-menu`, `panel-tab-menu`, `panel-tabs-single`, `panel-browser`, `panel-activity`, `panel-side`

**Workspace layout.** Compare `layout-terminal-narrow` and `layout-terminal-wide` with seven mock sessions plus the main terminal. Arrow Right selects Export tests while CSV fixture waits for input. The panel is dragged to 440 or 900 px in a 1600 px window. In `layout-sidebar-narrow` and `layout-sidebar-wide`, tab from Dismiss Woke to Unpin at 180 and 320 px. In `layout-queue-narrow` and `layout-queue-wide`, Find stays open above three queued messages and a draft. In `layout-reading-narrow` and `layout-reading-wide`, scroll to the first prompt and tab from Copy to Cite on the first answer with Jump to latest visible. The chat windows are 320 and 736 px wide. The design's before frames are reference states only.

**Parallel Crew goals.** Open `crew-goal-start-narrow` and `crew-goal-start-wide` from the Team slash picker. Compare `crew-goal-stages-narrow` and `crew-goal-stages-wide` with `crew-goal-timeline-narrow` and `crew-goal-timeline-wide` at 320 and 1440 px. The same invoice goal opens in Crew Activity. Stages shows prerequisites. Timeline uses recorded queue, execution and finish times for each attempt. Select the failed CSV check to read the evidence.

**Team setup in chat.** In `layout-team-narrow` (320 px) and `layout-team-wide` (1440 px), the Crew mock opens a thread in Team mode with an unsent draft. Compare Set up team and Run Solo once above the composer while reading history. The buttons move below the explanation when the available space is too narrow for one row.

**Panel workflow.** On `t-approval`, the preview edits `approvals.rs`, visits the other tools and returns to Changes. It drags the separator inside a 1600 px window and checks the resulting panel width. Compare `panel-workflow-320`, `panel-workflow-380`, `panel-workflow-520`, `panel-workflow-720`, `panel-workflow-more` and `panel-workflow-add`.

**Panel contents.** `panel-workflow-changes`, `panel-workflow-changes-wide`, `panel-workflow-file-menu`, `panel-workflow-editor`, `panel-workflow-browser`, `panel-workflow-details`. The mock supplies one edited file and a blank browser address bar. Check duplicate filenames, waiting devices, session restoration and streaming separately in component and end-to-end tests.

**Changes, in the side panel.** `changes-default`, `changes-empty`, `changes-error`, `changes-loading`, `changes-view-menu`, `changes-compare-menu`, `changes-find`, `changes-file-menu`, `changes-more-files`, `changes-turn-picker`, `changes-commit-picker`, `comment-select`, `comment-pending`

**The file editor.** `editor-default`, `editor-unsaved`, `editor-find`, `editor-goto`, `editor-tab-menu`, `editor-close-confirm`, `editor-loading`

**Settings, one page for each section.** `s-general`, `s-appearance`, `s-chat`, `s-diffs`, `s-keybindings`, `s-providers`, `s-threads`, `s-tasks`, `s-projects`, `s-source-control`, `s-worktrees`, `s-maintenance`, `s-labs`, `s-about`, `s-archive`

**Settings → Providers, the provider frame set (Pass 618; extended in Pass 620 at design revision `79e704bf`, 26 design frames) plus state captures (unsupported config, stale behavior, executable overrides).** `providers-index`, `provider-deepseek`, `provider-deepseek-repair`, `provider-antigravity`, `provider-codex`, `provider-claude`, `provider-pi`, `provider-opencode`, `provider-connection-binding`, `provider-behavior`, `provider-behavior-variant`, `provider-behavior-stale`, `provider-antigravity-behavior`, `provider-config`, `provider-config-conflict`, `provider-config-unsupported`, `provider-usage`, `provider-unknown`, `provider-readiness-states`, `provider-readiness-shared`, `provider-narrow`, `provider-executable`, `provider-executable-missing`. They open on the development mock's `providers*` scenarios (the six priority harnesses, the limited custom adapter and OpenCode's Work/Personal accounts); `provider-narrow` is drawn at 420 px. `provider-behavior` and its variant/Antigravity siblings draw the live behavior readback (`providers`, `providers-variant`, `providers-antigravity-behavior`); `provider-behavior-stale` draws the 409 `model_generation_stale` write refusal (`providers-behavior-stale`); `provider-executable` draws the Locate executable dialog (`providers`); `provider-executable-missing` draws a saved broken override and its Runtime warning (`providers-executable-missing`); `provider-config` draws Codex's supported profile with a preview (`providers`); `provider-config-conflict` draws the 409 conflict from `providers-config-conflict`; `provider-config-unsupported` draws OpenCode's native-reopen state (the backend does not edit OpenCode's profile). The Pass 620 design set adds `provider-behavior-stale`, `provider-role-defaults`, `provider-config-recovered`, `provider-config-unsupported`, `provider-executable`, `provider-executable-missing` and `provider-executable-conflict`, adds Model/Offered columns and selection layers to the Behavior frames, and ad... (line truncated to 2000 chars)

**Keybindings, Reset to default** (Engineer designs v282), on `#/settings/keybindings` over the mock's `keybindings-reset-moved` and `keybindings-reset-clash` scenarios: the More menu on a changed rule with its built-in key as the item's shortcut, the same menu on a default rule with Reset to default off and the “Already the default” tip, the row back on its built-in key with the reset toast and Undo, the rule custom again after Undo, a reset onto a key another rule uses with the amber banner and both rows' amber caps, and the menu in a narrow window. `s-x-keys-reset-menu`, `s-x-keys-reset-menu-default`, `s-x-keys-reset-done`, `s-x-keys-reset-undone`, `s-x-keys-reset-clash`, `s-x-keys-reset-narrow`

**Snap Shot, settings and the draft flow** (K49, docs/snapshots.md), drawn on the dev-only mock at `#/preview/snapshot?frame=<id>`. Settings: `snapshot-settings-off`, `snapshot-settings`, `snapshot-settings-shortcut`, `snapshot-settings-conflict`, `snapshot-settings-excluded`, `snapshot-settings-accessibility`, `snapshot-settings-windows`, `snapshot-settings-linux`, `snapshot-settings-off-narrow`, `snapshot-settings-narrow`, `snapshot-settings-excluded-narrow`. The composer and the draft: `snapshot-composer-button`, `snapshot-composer-button-narrow`, `snapshot-draft`, `snapshot-details`, `snapshot-capturing`, `snapshot-captured`, `snapshot-no-thread`, `snapshot-excluded`, `snapshot-excluded-narrow`, `snapshot-failed`, `snapshot-failed-no-window`, `snapshot-failed-too-large`, `snapshot-failed-timeout`, `snapshot-failed-error`, `snapshot-failed-narrow`, `snapshot-narrow`. Setup: `snapshot-setup-mac`, `snapshot-setup-asked`, `snapshot-setup-denied`, `snapshot-setup-accessibility`, `snapshot-setup-granted`, `snapshot-setup-windows`, `snapshot-setup-narrow`.

**Usage, the Limits tab.** `usage-claude-windows`, `usage-claude-windows-unavailable`, `usage-claude-windows-loading`, `usage-claude-windows-narrow`, `usage-claude-windows-near`, `usage-claude-windows-reached`, `usage-claude-windows-signedout`, `usage-providers`, `usage-providers-error`. The Pass 620 design set (revision `79e704bf`) aligns `chat-context-usage` (strip plus the retained compact ring in the composer toolbar), `usage-loading` and `usage-error` (callout restyles above the kept scan line, tiles and legacy chart, with inline Retry).

**Crew, Autopilot by area** (Crew Designs v39). `autonomy-table`, `autonomy-tripped`, `autonomy-demoted-ceiling-lowered`, `autonomy-recovering`, `autonomy-criteria-met`, `autonomy-restored`, `autonomy-lowdata`, `autonomy-empty`, `autonomy-repos`, `autonomy-entry`, `autonomy-override`, `autonomy-override-warning`, `autonomy-override-off-warning`, `autonomy-thresholds`, `autonomy-narrow`

**Crew, the guard, path classes and routing** (Crew Designs v39). `guard-held`, `guard-denied-no-second`, `guard-denied`, `guard-approved`, `guard-approved-person`, `guard-approved-person-unknown`, `guard-settings`, `classes-list`, `classes-error`, `classes-test`, `classes-edit`, `classes-narrow`, `classes-pinned-ref-blocked`, `route-log-none`, `route-log`

**Crew, the background create form and its daily budget**, on the mock's `crew-background` scenario. `background-new`, `background-new-label`, `background-new-schedule`, `background-create-daily-max`, `background-create-daily-min`, `background-create-daily-invalid`, `background-create-daily-range-per-run`, `background-create-daily-range-empty`, `background-create-daily-range-hours`, `background-create-daily-range-name-label`, `background-create-daily-range-narrow`

**Crew, KC2 a task whose worker could not be stopped** (Crew Designs v125, `kc2-close-lead-could-not-stop` and `kc2-close-lead-could-not-stop-board`), on the live inbox and Board over the mock's `crew-could-not-stop` scenario. Both the Inbox row and the Board card draw. `kc2-close-lead-could-not-stop`, `kc2-close-lead-could-not-stop-board`

**Crew, KC3 the Taskboard's words** (Crew Designs v147, `needs-one-source-working-board` and `needs-one-source-board`), on the live Board over the mock's `crew-board-working` and `crew-board-needs-kinds` scenarios: the Working line on each card whose worker owns live work, the empty Needs you column's sentence, and the amber sentence each needs-you kind draws. The dashboard, Map and Inbox frames are separate PRs; "A command needs your approval" and "The review waits for you" have no kind in the field yet, so the frame draws more than the build. `needs-one-source-working-board`, `needs-one-source-board`

**Crew, KC3 the dashboard's Right now row** (Crew Designs v149, `needs-one-source-dashboard`), on the dashboard over the mock's live sample: the Needs you and Working tiles with each kind's own row and the line under each. The frame draws exactly the built row: no Idle tile and no "A command to approve" or "A review that waits" row, because the service has no such kind (Crew Designs pass 185). `needs-one-source-dashboard`

**Crew, KC3 the Map's Working word** (Crew Designs v147, `needs-one-source-working-not-idle`), on the live Map over the mock's `crew-map-working` scenario: "Working" replaces Running and Verifying on a worker that owns live work, the muted why line sits under its task, and the summary above the engines counts workers, those working and those that need you; no idle count, because the service sends none. `needs-one-source-working-not-idle`

**Crew, KC8 the resumed task's inbox row** (Crew Designs v145, `kc8-resumed-inbox`), on the live inbox over the mock's `crew-worker-stopped-twice` scenario: the Stops row for a task whose worker stopped twice after its one resume, with Dismiss alone and the note under the list; the card, the zoom and the ledger frames are separate. `kc8-resumed-inbox`
**Crew, KC3 the Inbox's merge that waits for review** (Crew Designs v149+, `needs-one-source-inbox` row 3), on the live inbox over the mock's `crew-merge-waiting` scenario: the Merges row of a merge that landed and waits for the person's review, named by the Review queue read (its candidate branch, engine, model and risk), reading "The merge waits for you" with Open in the Review queue alone; the frame's other rows are separate PRs. `kc3-merge-waiting`

**Crew, KC4 a background start the disk guard refused** (Crew Designs, `kc4-low-disk-background-run`), on the live Background tab over the mock's `crew-background-disk-low` scenario: the newest row of Recent runs reads "Not started · Disk", and the crew's last-run cell says the same. `kc4-low-disk-background-run`

**Crew, the KC6 watches** (Crew Designs v129, the `watch-*` frames), on the real Background routes over the mock's `crew-background-watch*` scenarios. The list that mixes watches with the other crews, the create dialog's Watch fields, its two actions and its range and service refusals, and each watch's own page in its state; the change table alone draws in the Preview chunk, and the two needs-you rows draw in the live inbox. `watch-list`, `watch-setup`, `watch-setup-template`, `watch-setup-error`, `watch-setup-refused`, `watch-setup-narrow`, `watch-setup-saved`, `watch-passing`, `watch-failing`, `watch-still-failing`, `watch-recovered`, `watch-paused`, `watch-command-error`, `watch-failing-template`, `watch-history`, `watch-needsyou`

**Crew, KC6 a run's own page and a watch's refused starts** (Crew Designs v142+, frames `background-run-detail` and `watch-could-not-start-reasons`, read at git:21f05ae54fa2682b0d9795fb3588c63dd59420ed): on the real Background routes over the mock's `crew-background-run-detail` and `crew-background-watch-refused` scenarios. "Open the run" on the watch's banner opens the run's own page from the one run read: Crew, Template, Ran at, Ended, State, Spent, Review waiting and Crew id, and no log, tail, cost or action; "Recent runs" goes back to the list, and a run the read does not have draws nothing so the list stays. A refused template start's change row reads `Could not start <template>: <sentence>` in core's own words, and a row that kept no refusal keeps "Raised in Needs you.". `background-run-detail`, `watch-could-not-start-reasons`, `watch-failing-template`

**Account and sync.** `settings-account-gate-off`, `acct-settings-signed-out`, `acct-signin`, `acct-signin-wrong-password`, `acct-signin-network`, `acct-signup-invite`, `acct-signup-details`, `acct-signup-password`, `acct-signup-password-weak`, `acct-signup-password-mismatch`, `acct-signup-password-network`, `acct-signup-check-failed`, `acct-signup-email-code`, `acct-signup-code-wrong`, `acct-signup-code-network`, `acct-signup-done`, `acct-2fa-code`, `acct-settings-signed-in`, `acct-settings-paused`, `acct-settings-loading`, `acct-settings-error`, `acct-settings-offline`, `acct-signup-check`, `acct-2fa-closed`, `acct-reauth`, `acct-reauth-network`, `sync-line`, `acct-device-waiting`, `acct-device-approved`, `acct-device-denied`, `acct-device-timeout`, `acct-device-enter-digits`, `acct-device-codes-mismatch`, `acct-device-digits-locked`, `acct-device-approve-digits`, `acct-device-check-failed`, `acct-settings-not-connected`, `sync-popover-not-connected`, `acct-connect-workspace`, `acct-connect-progress`, `acct-connect-done`, `signout-other-device-removed`, `devices-waiting-approval`, `acct-device-approve-prompt`, `devices-list`, `devices-remove-confirm`, `signout-confirm`, `signout-everywhere`, `sync-popover`, `sync-popover-offline`, `sync-popover-failed`

The existing ordinary Full-mode missing-second-engine drawer is `approval-one-vendor` (live mock scenario `crew-one-vendor`).
It offers Sign in and Dismiss and grants no action.

## Add a screen

Live Flow review consent and badges: `flow-offline`, `lane-same-engine`, `lane-same-engine-full`. The Flow task zoom's artifacts view (Crew Designs, frame `flow-artifacts`), from `GET /api/crew/flow/tasks/{id}/artifacts` on the mock's `crew` scenario, opened from the zoom's Artifacts button: the checks each row names, the artifacts they named and the diff pinned to its base commit. `flow-artifacts`. The Flow task zoom's gates view (Crew Designs, frame `flow-gates`), from the per-task detail read on the mock's `crew` scenario, opened from the zoom's Gates button: one card per gate with who decided it, its reviewer lane, its reason once the task is over and its time. `flow-gates`.
The 3-tab Team home over the mock's `crew` scenario: `crew-home-team`. The Bot Face avatar system's hero roster, six motion states, pill strip and scale reference on the dev-only showcase (engineer-designs' `crew-bot-faces`): `crew-bot-faces`.
The wide Map tree and the swim lanes, built from the map and message reads: `crew-map`, `lanes-main`.
Approved review controls: `lane-remove-reason`, `settings-acp-tier-editor`. Crew, Settings › Worker provider (Crew Designs v75): `settings-crew-worker-provider`, `settings-crew-worker-provider-any`, `settings-crew-worker-provider-narrow`. Crew, Settings › Crew's Daily digest row (frame `settings-crew`, designs at git:f6c061bb5da71b7616e9cfc1e197b390a4fab448): `settings-crew`.
These retain the beta stage list; the planned graph and PR cards are not drawn.

Crew, the escape log and its check frames (Crew Designs v79), on the real escape routes: `escape-log`, `escape-empty`, `escape-low-sample`, `escape-error`, `escape-possible`, `escape-detail`, `escape-detail-tooling`, `escape-confirmed`, `escape-dismissed`, `escape-gap`, `escape-check-proposed`, `escape-check-writing`, `escape-check-approve`, `escape-check-proven`, `escape-check-invalid`, `escape-check-retry`, `escape-check-withdraw`, `escape-check-withdrawn`, `escape-limit` (its banner follows retention: old dismissed, then possible, escapes are removed to make room, confirmed escapes and escapes with a check are kept, and a log of only kept escapes refuses; the kept count reads Not measured), `escape-settings` (on the thresholds read) and the log's narrow variants `escape-narrow-window` and `escape-narrow-panel` (a 640 px window and the 320 px side panel; the panel draws on its own at 320 px). Still drawn samples, matched to v79 because no read carries their data: `escape-report` (the mark dialog, which opens from a merge when Crew Review is live, though still rendered with sample data here). `escape-dashboard` and the Route cards `escape-route-counts` and `escape-route-shifted` are live: they read the built `GET /api/crew/escapes/report` and `GET /api/crew/escapes/counts` (`crates/orbynd/src/routes/crew_ops/crew_escapes.rs:26`) through `LiveEscapeDashboard.tsx` and `LiveRouteCounts.tsx`. The create-check proposal form stays the v20 drawn sample.

Crew, the escape detail below its narrow breakpoint (Crew Designs v149, frames `escape-detail-narrow` and `escape-detail-tooling-narrow`), on the real escape routes over the mock's `crew-escapes` scenario, at a 640 px window: below 640 px of the page's own width (the 322 px column Settings gives the page counts) the two columns become one, the boxes come before the Timeline, and each Timeline row keeps its time on a line above the icon and text. `escape-detail-narrow` (the escape `escape-detail` names), `escape-detail-tooling-narrow` (the one `escape-detail-tooling` names).

Crew, Settings › Review capacity (Crew Designs v77), on the real capacity and settings routes: the editor that Change the limit and Set a limit open, that editor in a 640 px window, and a save the service refused for want of the person key — `capacity-settings-editor`, `capacity-settings-editor-narrow`, `capacity-settings-editor-error`.

Crew, skill proposals and the skills added from lessons (Crew Designs v129, KC9), on the real routes and the mock's `crew-proposals` scenarios: the proposal waiting on the Lessons page and its narrow card, nothing proposed, the pattern that lost a lesson and its stale review, the approve and dismiss confirms, the review page and its narrow layout, the refused edit, the write in flight, the refused write, the Lessons page after an approve, the Proposed and Added from lessons groups on the Skills page (and the line while nothing is added), and the skill added from lessons on its own page — `kc9-skill-proposal-card`, `kc9-skill-proposal-card-narrow`, `kc9-skill-proposal-none`, `kc9-skill-proposal-stale`, `kc9-skill-proposal-review-stale`, `kc9-skill-proposal-confirm`, `kc9-skill-proposal-dismiss-confirm`, `kc9-skill-proposal-approved`, `kc9-skill-proposal-review`, `kc9-skill-proposal-review-narrow`, `kc9-skill-proposal-review-refused`, `kc9-skill-proposal-approving`, `kc9-skill-proposal-approve-failed`, `kc9-skill-proposal-skills-item`, `kc9-skill-proposal-skill-added`, `kc9-skills-added-group`, `kc9-skills-added-group-empty`. The dismissed state (`kc9-skill-proposal-dismissed`) is drawn by the tests rather than the shooter: confirming it needs a second click on a button the card behind the dialog names the same way.

Crew, a lesson's card and its states (Crew Designs v125, KC5), on the real lessons routes and the mock's `crew-lessons`, `crew-lessons-off`, `crew-lessons-states` and `crew-proposals-approved` scenarios, whose sample lessons follow the design's states: the card, its edit form, a lesson turned off, a correction for all repositories, the promote confirm, the refusal the contract gives a lesson that names a path, the move-back confirm, the add form, the list right after a delete with its Undo toast, a lesson over the five-lesson limit, one that became a skill, one kept out by the repository's switch, one left out of a brief, the escape and revert sources on a repository lesson, and the add's saved card — `lessons-card`, `lessons-edit`, `lessons-disabled`, `lessons-from-correction`, `lessons-promote-confirm`, `lessons-promote-refused`, `lessons-move-back-confirm`, `lessons-add`, `lessons-deleted-undo`, `lessons-card-not-in-brief-cap`, `lessons-card-not-in-brief-skill`, `lessons-card-not-in-brief-switch-off`, `lessons-left-out`, `lessons-from-escape`, `lessons-from-revert`, `lessons-add-saved`. The states that need a write to fail are drawn from the mock's own failing writes (the `crew-lessons-add-secret`, `crew-lessons-add-fails`, `crew-lessons-save-fails` and `crew-lessons-delete-fails` scenarios): the scan's refusal of an add, and the add, save and delete failures — `lessons-add-refused`, `lessons-add-failed`, `lessons-save-failed`, `lessons-delete-failed`.

Crew, the reviewer backtest (Crew Designs v23), on the real 4n routes and the mock's `crew-backtest` scenarios: `backtest-estimate`, `backtest-report` (the run named in the hash: `?id=run-4n`) and `backtest-stopped` (`?id=run-stopped`). The backtest page reads start-view: `entry-crew-backtest-page` (the project never ran one), `entry-crew-backtest-page-last-finished`, `entry-crew-backtest-page-last-stopped`, `entry-crew-backtest-page-running`, `entry-crew-backtest-page-narrow-window`, `backtest-lanes-reading`, `backtest-lanes-error` (Try again), `backtest-lanes-kind-not-recorded`, `backtest-lanes-budget-not-set`, `backtest-lanes-last-failed` and `backtest-lanes-narrow-window`; `backtest-lanes-data-map` is the contract drawing rather than a screen, so it has no catalog entry. The settings, over-budget, running, vendors, escapes, unmatched, lane-failed, empty, low-history, lane-picker and narrow frames stay drawn sample data until their own pull requests.

Crew session view (Crew session frames, designs at Pass 620, revision `79e704bf`): the thread-scoped panel with Environment, Workers, Shared tasks, Background jobs, Questions (when present), Context (when present) and Monitoring notices over a fixture of 3 workers / 8 tasks / 12 jobs — `crew-session-panel`, and the same panel in a 420 px window — `session-panel-narrow`. `session-panel-questions` is the design frame scrolled to Questions, Context and Monitoring notices, with worker/task links; `crew-deliverables` is the upcoming Deliverables section (Verified/Presented/Changed/Missing/Moved, Present/Remove by task changed files, guarantee); the W5 store and read model now exist; the app UI still draws its truthful “Unavailable” section until W11 renders them. The two-pane direct bot conversation with its own recipient selector and draft — `crew-direct-draft`, the worker's ten to-dos expanded in source order — `crew-todos-expanded`, per-worker context inclusion with evidence levels — `crew-context`, and the worker's recorded question/answer outline (pending, answered with advertised labels, a secret prompt with no answer; asked and decided times; options, multi-select and other-allowed flags) in the Explain Questions tab — `crew-questions`. Question rows come from the session view's recorded question outline (R4) and also draw in the session panel's Questions section, linking to the worker and shared task when both are in view; typed free text and secret answers never appear. These frames read the session view, worker transcript, context-injection and compaction events through request fixtures on the mock's `crew` scenario; they start no run.

Crew, KC10 device notifications: the Settings row is built (Crew Designs v140 frames `kc10-notify-settings*`, system-off drawn by the shooter as `kc10-notify-settings-system-off`; on, off, denied, denied-narrow and not-asked are covered by DeviceNotifications.test.tsx because the shooter cannot set the notification permission); the cards themselves stay system notifications, not screens.

1. If the screen needs data the mock does not have, add a scenario to `web/mock/api.ts` (and its fixtures to `web/mock/fixtures.ts`).
2. Add an entry to `catalog.mjs`: `route`, `scenario`, `pre` (requests to hold or fail before the page opens), `steps` (click, fill, press, resizePanel, route, offline) and `wait` for states that show only after a delay.
3. List the id here (a test fails until you do), render it locally and look at all three themes.

## Development only

The tools live in `web/tools/pr-preview/`, outside `src/`: nothing in the app imports them (a test checks), and the mock API they draw on is a dev-server
feature that `scripts/assert-no-mock.mjs` keeps out of every production build.