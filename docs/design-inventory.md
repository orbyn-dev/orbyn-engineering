# Design inventory

## Engineering workspaces · Pass 617

The current source is the Engineering gallery in
[Orbyn Designs](https://github.com/orbyn-dev/orbyn-designs/blob/main/artifacts/engineer-designs.html). The [Engineering brief](https://github.com/orbyn-dev/orbyn-designs/blob/main/kit/engineering/brief.md) explains the migration and motion rules. The five gallery URLs share a single generator.
Previous passes below document historical coverage and do not define the new UI.

| Journey | Frames | Implementation and verification |
| --- | --- | --- |
| Start and resume | `launch`, `launch-slow`, `launch-error`, `first-run`, `trust`, `sign-in`, `warm`, `project-picker` | Desktop loader, web first paint, onboarding and loaderPage tests |
| Chat | `chat-empty`, `chat-focus`, `chat-solo`, `chat-live`, `chat-queued`, `chat-approval`, `chat-history`, `chat-recovery`, `narrow-chat` | DraftView, ThreadView, bot faces and `web/e2e/real/workspace/chat-motion.spec.ts` |
| Code | `code-empty`, `code-editor`, `code-search`, `code-git`, `code-terminal`, `code-conflict`, `code-split`, `code-dirty`, `code-quit`, `code-quit-failed`, `narrow-code` | Checkout API, CodeMirror and `web/e2e/real/workspace/code-workspace.spec.ts` |
| Crew | `crew-team`, `crew-setup`, `crew-bots`, `crew-activity`, `crew-handoff`, `crew-futures-entry`, `crew-futures-review`, `inbox`, `inbox-empty` | Project roster, current run, Futures, shared decisions and Crew tests |
| Work and preferences | `work-reviews`, `work-diff`, `work-issues`, `work-scheduled`, `preferences`, `preferences-unsaved`, `archive`, `account` | Shell destinations, grouped preferences and `web/e2e/real/workspace/workspace-layouts.spec.ts` |
| Specialist surfaces | `launcher`, `tray`, `preview-devices`, `preview`, `project-settings`, `skills`, `memory` | Open from the relevant command or project. Preserve device permissions and the originating selection. |

The browser specifications cover representative transitions and layouts.
They do not establish native platform parity or approval for every frame.

## Watch this step · Pass 613

[Orbyn Designs](https://github.com/orbyn-dev/orbyn-designs) tracks these states in [Pass 613](https://github.com/orbyn-dev/orbyn-designs/tree/2d75a20b07fe1bcf5999095a0fa45c8bf2a62869) in `artifacts/engineer-designs.html` and `briefs/engineering-design-match`. The match kit uses each frame ID to open the matching app view in Light, Dark and Dim.

| Surface | Frame IDs |
| --- | --- |
| Linked pull request and setup | `crew-step-watch-setup`, `crew-step-watch-checks-only`, `crew-step-watch-conflict`, `crew-step-watch-error` |
| Waiting for checks | `crew-step-watch-waiting`, `crew-step-watch-pending`, `crew-step-watch-paused` |
| Needs you, handoff and recovery | `crew-step-watch-failed`, `crew-step-watch-blocked`, `crew-step-watch-assigned`, `crew-step-watch-handoff`, `crew-step-watch-recovered` |
| Binding and coverage | `crew-step-watch-stale`, `crew-step-watch-limited`, `crew-step-watch-offline`, `crew-step-watch-degraded`, `crew-step-watch-revoked` |
| Revision history and stop | `crew-step-watch-superseded`, `crew-step-watch-closed`, `crew-step-watch-stopped` |
| Activity, compact layout and secondary repositories | `crew-step-watch-activity`, `crew-step-watch-narrow`, `crew-step-watch-secondary` |

## Historical inventory

**Recount, 2026-11-20.** The screen table was re-checked against `origin/main`
(`38ece38f`) and the published designs ([`orbyn-designs`](https://github.com/orbyn-dev/orbyn-designs) `main`, read from `artifacts/`).
Each row's status now says whether the screen is built, preview-only, missing or
unverified, read from the code and the frame ids rather than copied from the earlier
snapshot. It is a code check, not an eye review: no row was compared side by side with
its frame, and copy, spacing, colour and motion are still unreviewed. Frame ids were read
from the artifacts' `<section id>` entries, not from the Designer's audit. The engineer
artifact now publishes 904 frames. Crew (448 frames), Components (25) and Motion (69) are separate artifacts, not part of that count; this table still
holds the 231 Phase 0 rows, so frames added since (the redesigned shell, Crew, the file
editor, hunks, comments and the rest of the pull request states) are not rows here and
are not counted below. 212 of the 231 ids are still in the engineer artifact; the other
19 rows' frame ids no longer exist in the artifacts (the
Diff and Files panels were redesigned as Changes and the left-bar explorer):
`panel-diff`, `panel-files`, `x-diff-empty`, `x-diff-loading`, `x-diff-error`,
`x-diff-binary`, `x-diff-huge`, `x-diff-conflict`, `x-diff-staged`, `x-diff-comment`,
`x-diff-search`, `x-diff-menu`, `x-diff-split`, `x-files-empty`, `x-files-loading`,
`x-files-error`, `x-files-search`, `x-files-large` and `x-files-menu`; their status is
read from the replacement code. The motion table was not re-reviewed in this recount.

**Frames applied after the recount (not rows, not eye-reviewed).** From Engineer v186
(orbyn-designs #374 and #376): `x-term-split`, `x-term-split-down`, `x-term-split-menu`,
`x-term-split-max`, `x-term-pane-close`, `x-term-tab-close`, `x-term-end-confirm`
(tab X ends every pane), `editor-comment-out-of-date` (card content only, not inline),
`cursor-thread-mode-refused`, `-auto-edits`, `cursor-thread-refused-engine` and
`cursor-thread-details-other-engine` (all Planned), and Crew's `crew-cursor-reviewer-only`.
Not checked: `x-term-split-narrow`, the narrow Cursor and Crew frames (no narrow-specific code was
added) and the Rename and Move to window items (Planned in the frame, not built).

`built` means a component renders the screen in the app (on a live route or in the
thread's own view); it does not mean the screen matches the design. `preview-only` means
the only implementation is the dev-only `__ORBYN_PREVIEWS__` sample screen. `missing`
means no implementation was found. `unverified` means the code was not enough to decide.
Component paths are under `web/src` and some line numbers are approximate; each phase
re-verifies its rows. Sources of truth and the token file are in
[design.md](design.md#sources-of-truth).

## Crew Futures · Planned · Pass 610

The [Engineering gallery](https://github.com/orbyn-dev/orbyn-designs/blob/main/artifacts/engineer-designs.html)
owns the visual reference. These additions are separate from the Phase 0 counts.
Review results appear in the Team timeline. Open the other frames through
**Team → Explore consequences** in a trusted local project. Setup opens directly.
Opening the dialog reads history without starting or saving a replay.

| Frame ID | App surface | Verification |
| --- | --- | --- |
| `crew-futures-review` | Team result, review warnings, decisions and original summary | Independent review state stays separate from turn completion |
| `crew-futures-entry` | Team composer action, affected-decision callout and immediate setup | Hidden in Solo and remote sessions |
| `crew-futures-setup` | Example, experiment and optional model | Storage, read behavior and policy |
| `crew-futures-preview` | Frozen revision and replay controls | Stale input, cancellation and errors |
| `crew-futures-paradox` | Two histories before and after the default changes | Keyboard toggle and choice |
| `crew-futures-recorded` | Saved choice (`Project rule` vs `Example`), `Supersedes v1` chain and second replay | Personal choice survives; binding rules stay distinct from examples |
| `crew-futures-history` | Project history, active rules, side-by-side conflicts, stale/unknown evidence and confirmed deletion | Reopen after reload; conflicting rules shown without silent choice |
| `crew-futures-skills` | Observed skill read-proof (`Verified read`, `Unobserved`, `Unavailable`) and verification check state | Selected, restricted and missing skills retain checks |
| `crew-futures-rehearse` | Policy lock comparison | Restored choices for both candidates |
| `crew-futures-combine` | Selected behaviors and combined result | All selected examples pass |
| `crew-futures-conflict` | Incompatible choices and revision | Counterexample and focus return |
| `crew-futures-stress` | Bounded offline restarts | First failure and independent repeats |
| `crew-futures-narrow` | 390px decision, `Project rule` vs `Example` and `Supersedes v1` | No page overflow in Light, Dark or Dim |

Implementation lives in [crew/futures](../web/src/features/crew/futures/) with
[real-service coverage](../web/e2e/real/crew-futures.spec.ts) and
[interaction tests](../web/src/features/crew/futures/Futures.test.tsx).
The real-service spec captures app screenshots separately from the design gallery.

## Crew Next-Gen Harness Surfaces · Planned · Pass 614

[Orbyn Designs](https://github.com/orbyn-dev/orbyn-designs/pull/1023) (`9dc94b54`) defines these five surfaces inside the existing 3-tab Crew home (**Team | Activity | Inbox**) with zero new tabs, dashboards, or toggles, pairing wide (1440 px) and narrow (390 px) parity across Light, Dark, and Dim themes.

| Frame ID | App surface | Verification |
| --- | --- | --- |
| `crew-continuity-fallback` | Continuity pause (`PauseForOwner`), `Strict (NoSilentModelSwap)` default vs opt-in `Authorized fallback`, persisted hold reset, `Resume` / `Abandon`, and provider hold clearing | NoSilentModelSwap remains default; external actions always pause for owner |
| `crew-workspaces-takeover` | Role-scoped workspaces strip, expiring role grants (`Read`, `Write`, `Deploy preview`, `Revoke`), and epoch-gated `Take control` / `Release control` bar with `SecretGuard active` | Grants revoke cleanly; browser control is epoch-gated with SecretGuard notice |
| `crew-reality-compare` | Side-by-side Parallel Reality Testing candidate matrix (shared base revision, fixture digest, hard gates, p95 latency, memory, trade-off summary) and `No winner` / `Inconclusive` state | Zero AI-preference badges; owner decides from objective measurements |
| `crew-return-briefing` | Deterministic, LLM-free `Return Briefing` card (verified outcomes, unresolved blockers, challenged decisions, paused checkpoints, regressions) and conditional routine approval pause | Zero generative text; ledger-only deterministic summary |
| `crew-feature-health` | Continuous Feature Maintenance text badges (`Verified`, `At risk`, `Invalidated`, `Restored`), bound decisions/checks, bounded repair action, and reversible `Pause watcher` toggle | Never color-only; pausing watcher preserves all bound decisions and evidence |

Implementation lives in [crew/nextgen](../web/src/features/crew/nextgen/) with
[unit tests](../web/src/features/crew/nextgen/NextGenCards.test.tsx).

## Quiet Chief (Tool-Call-Only User Comms) · Design-Ahead · #4668

[Orbyn Designs](https://github.com/orbyn-dev/orbyn-designs/pull/1138) (`43c84b5b`) adds five frames in `artifacts/engineer-designs.html` and `briefs/engineering-design-match/` covering Light, Dark, Dim, and 390 px narrow parity while preserving the 4-slot topbar budget (`data-topbar-budget="4"`) and three-color discipline (Ink / Amber / Red).

| Frame ID | App surface | Verification |
| --- | --- | --- |
| `chat-chief-quiet-live` | Quiet Chief thread while coordinating internally with parallel workers active: calm clickable footer status (`Chief is coordinating…` / `Drafting update…`), `<LiveBotActivityLine>`, zero raw Chief tools/thinking in main chat | 4-slot topbar untouched; zero raw Chief tool names exposed in live status |
| `chat-chief-quiet-comms` | Main-chat `ChiefMessageKind` treatments (`update`, amber `question` + `Needs your decision` pill, `final` + clickable `worker_refs` chips, `fallback` + `Captured from work log · Inspect`) and `crew.chief_empty_notice` amber warning row | Three-color discipline; WCAG >= 4.5:1 across Light, Dark and Dim |
| `chat-chief-quiet-worklog` | Docked right-side `PanelHost` `Activity -> Work log` slot (private scratchpad, collapsed reasoning & raw tools, `<crew-bot-results>` wake, `crew_tell_user` `"Jump to chat"`, filter chips + search) and `SessionPanel` quiet `"Chief work log"` jump row | Injected via `ThreadView -> PanelBody` `activitySections.workLog` slot (zero `features/panels -> features/thread` imports) |
| `chat-chief-quiet-narrow` | 390 px narrow layout pairing touch-friendly quiet chat (`worker_refs` chips) with `PanelHost` `sheet` mode for `Activity -> Work log` | Zero horizontal overflow; keyboard/touch reachable |
| `chief-settings-comms` | `CrewSettingsPage` `Chief communication` segmented control (`Standard` / `Comms only`) at Global & Project scope with MCP auto-fallback helper line, plus `ThreadHeaderMenu` (`...`) per-thread `"Quiet Chief (comms only)"` toggle | Reversibly toggles next-turn mode without altering past turns |

Tracked by `#4668` (`#4674`, `#4675`, `#4676`).

## Screens (231)

**Tools update.** The [route registry](../web/src/product/state/route.ts) and
[shell](../web/src/app/shell/routes.tsx) expose Skills, Memory and Gate. With Crew Preview
enabled, `#/gate` redirects to Crew. Otherwise it shows standalone history. The
[thread Gate](../web/src/features/panels/gate/runEvidence.ts) reads automated checks for
the exact worker run. Unknown, pending, blocked and stale evidence cannot establish a pass.
A pass applies to the reviewed commit and conveys no human approval.

Three embedded views sit outside the original screen count. These are source checks.
Visual proof remains open.

| View | Acceptance check |
| --- | --- |
| [Activity · Loaded](../web/src/features/panels/activity/activityView.ts) | A recorded `skill.loaded` event identifies a device or library source and shows the library revision when supplied. Library availability alone proves neither invocation nor memory retrieval. |
| [Crew Activity · Diagram this run](../web/src/features/crew/home/RunDiagram.tsx) | Inspect a recorded task relationship, follow its evidence link, edit labels, view Mermaid source and export SVG. The standalone Diagrams screens remain missing. |
| [Session · Continue in new session](../web/src/features/thread/plan/PlanContinuations.tsx) | Preview the accepted revision and progress. Confirm a linked, empty Supervised Solo session in the same project with the same engine. Opening it starts no work and transfers no approvals or assignments. |

built: 196, preview-only: 4, missing: 27, unverified: 4. (The Phase 0 count was
exists: 98, partial: 68, missing: 60, preview-only: 5.)

| n | id | group | title | component | status | phase | Proof |
|---|---|---|---|---|---|---|---|
| 1 | `shell-console` | Shell and layouts | Console layout | `app/shell/Shell.tsx; product/state/ui/types.ts` | built | P1 | |
| 2 | `shell-ledger` | Shell and layouts | Ledger layout | `product/state/ui/types.ts; app/TitleBar.tsx:84; features/thread/LedgerPin.tsx` | built | P1 | |
| 3 | `shell-reading` | Shell and layouts | Reading layout | `app/readingNav.ts; app/shell/commands.ts` | built | P1 | |
| 4 | `welcome` | Getting started | Welcome | `features/onboarding/WelcomeWizard.tsx:152` | built | P1 | |
| 5 | `connect-agent` | Getting started | Connect an agent | `features/onboarding/WelcomeWizard.tsx:52` | built | P1 | |
| 6 | `add-project` | Getting started | Add a project | `features/workspace/palette/AddProjectPalette.tsx:392; product/ui/FolderBrowser.tsx` | built | P1 | |
| 7 | `trust` | Getting started | Trust this folder | `features/onboarding/TrustFolder.tsx:12` | built | P1 | |
| 8 | `no-projects` | Getting started | No projects yet (the draft view's fallback; the empty home is the Welcome page) | `features/onboarding/NoProjects.tsx:10` | built | P1 | |
| 9 | `new-thread` | Threads | New thread | `features/onboarding/DraftView/index.tsx` | built | P2 | |
| 10 | `approval` | Threads | Approve a command | `features/thread/ApprovalCard.tsx:24` | built | P2 | |
| 11 | `question` | Threads | The agent asks a question | `features/thread/QuestionCard.tsx:79` | built | P2 | |
| 12 | `plan` | Threads | Proposed plan | `features/thread/PlanCard.tsx:76` | built | P2 | |
| 13 | `subagents` | Threads | Subagents and queued messages | `features/thread/SubagentBar.tsx:40; features/thread/QueuedMessages.tsx:9` | built | P2 | |
| 14 | `composer` | Threads | Composer | `features/thread/composer/Composer.tsx:105` | built | P2 | |
| 15 | `composer-menus` | Threads | Access mode and slash commands | `features/thread/composer/Composer.tsx:243; features/thread/composer/ComposerTraits.tsx` | built | P2 | |
| 16 | `banners` | Threads | Thread states | `features/thread/ThreadBanners.tsx:19` | built | P2 | |
| 17 | `git` | Threads | Commit, push and worktrees | `features/thread/GitControl.tsx:16` | built | P2 | |
| 18 | `find` | Threads | Find, minimap and related threads | `features/thread/ThreadFind.tsx:34; features/thread/Minimap.tsx:14; features/family/FamilyChip.tsx:17` | built | P2 | |
| 19 | `thread-menu` | Threads | Thread menu and undo | `features/workspace/sidebar/threadMenu.tsx; features/workspace/sidebar/threadUndo.ts` | built | P2 | |
| 20 | `palette` | Threads | Command palette | `features/workspace/palette/CommandPalette.tsx:67` | built | P2 | |
| 21 | `thread-empty` | Threads | Loading, empty and error | `product/ui/states.tsx:9; features/thread/Transcript.tsx` | built | P2 | |
| 22 | `tc-collapsed` | Tool calls, every state | Collapsed groups | `features/thread/trail/ToolTrail.tsx:144` | built | P2 | |
| 23 | `tc-rows` | Tool calls, every state | Every kind of row, collapsed | `product/timeline/toolTrace.ts:49; features/thread/items.tsx:116` | built | P2 | |
| 24 | `tc-group-open` | Tool calls, every state | Group expanded | `features/thread/items.tsx:420` | built | P2 | |
| 25 | `tc-command-open` | Tool calls, every state | Command expanded | `features/thread/items.tsx:190; features/content/code/CodeBlock.tsx` | built | P2 | |
| 26 | `tc-output-capped` | Tool calls, every state | Output capped at 12 lines | `features/thread/trail/blocks/OutputBlock.tsx:16; features/thread/toolCalls.ts:374` | built | P2 | |
| 27 | `tc-output-all` | Tool calls, every state | All output, scrolling inside the block | `features/thread/trail/blocks/OutputBlock.tsx:66` | built | P2 | |
| 28 | `tc-running` | Tool calls, every state | Running, output streaming | `features/thread/items.tsx:190` | built | P2 | |
| 29 | `tc-running-group` | Tool calls, every state | Running group, collapsed and open | `features/thread/items.tsx:374,445` | built | P2 | |
| 30 | `tc-failed` | Tool calls, every state | Failed, with stderr in red | `features/thread/items.tsx:190` | built | P2 | |
| 31 | `tc-failed-collapsed` | Tool calls, every state | Failed, collapsed | `product/timeline/toolTrace.ts:116` | built | P2 | |
| 32 | `tc-timeout` | Tool calls, every state | Timed out | `features/thread/items.tsx:190` | missing | P2 | |
| 33 | `tc-denied` | Tool calls, every state | Blocked by the access mode, needs you | `features/thread/ApprovalCard.tsx:24` | built | P2 | |
| 34 | `tc-denied-resolved` | Tool calls, every state | After the choice | `features/thread/ApprovalCard.tsx:13` | built | P2 | |
| 35 | `tc-cancelled` | Tool calls, every state | Cancelled | `features/thread/toolCalls.ts:75; product/timeline/projection.ts:188` | built | P2 | |
| 36 | `tc-output-file` | Tool calls, every state | Output too large, saved to a file | `product/timeline/types.ts:32` | missing | P2 | |
| 37 | `tc-binary` | Tool calls, every state | Binary output | `features/thread/items.tsx:128` | missing | P2 | |
| 38 | `tc-empty` | Tool calls, every state | Empty output | `features/thread/items.tsx:137` | built | P2 | |
| 39 | `tc-long-hover` | Tool calls, every state | Very long command, collapsed | `features/thread/items.tsx:208` | built | P2 | |
| 40 | `tc-long-open` | Tool calls, every state | Very long command, expanded | `features/thread/items.tsx:190; features/content/code/CodeBlock.tsx:44` | built | P2 | |
| 41 | `tc-long-lines` | Tool calls, every state | Very long lines in output | `styles/thread.css:596; features/content/code/CodeBlock.tsx:11` | built | P2 | |
| 42 | `tc-many` | Tool calls, every state | Many groups, Expand all and Collapse all | `features/thread/items.tsx:410` | built | P2 | |
| 43 | `tc-focus` | Tool calls, every state | Keyboard focus on a row | `features/thread/trail/ToolTrail.tsx:225; features/thread/items.tsx:301` | built | P2 | |
| 44 | `tc-terminal` | Tool calls, every state | Open in terminal | `features/thread/trail/ToolTrail.tsx (no open-in-terminal action; ThreadHeaderMenu.test asserts it absent)` | missing | P2 | |
| 45 | `tc-read` | Tool calls, every state | Read file, with a line range | `features/thread/trail/blocks/FileBlocks.tsx:10` | built | P2 | |
| 46 | `tc-edit` | Tool calls, every state | Edit file, with a mini diff | `features/thread/trail/blocks/FileBlocks.tsx:34` | built | P2 | |
| 47 | `tc-create` | Tool calls, every state | Create file | `features/thread/trail/blocks/FileBlocks.tsx:72` | built | P2 | |
| 48 | `tc-search` | Tool calls, every state | Search, with a result list | `features/thread/trail/blocks/SearchBlock.tsx` | built | P2 | |
| 49 | `tc-list` | Tool calls, every state | List files | `features/thread/trail/blocks/ListBlock.tsx` | built | P2 | |
| 50 | `tc-fetch` | Tool calls, every state | Web fetch, with the page title | `features/thread/trail/blocks/RemoteBlocks.tsx:8` | built | P2 | |
| 51 | `tc-mcp` | Tool calls, every state | MCP tool, with server and arguments | `features/thread/trail/blocks/RemoteBlocks.tsx:38; features/thread/McpApp.tsx` | built | P2 | |
| 52 | `tc-subagent` | Tool calls, every state | Subagent, with a link to its thread | `features/thread/trail/blocks/RemoteBlocks.tsx:57; features/thread/SubagentBar.tsx` | built | P2 | |
| 53 | `tc-plan` | Tool calls, every state | Plan or to-do update | `features/thread/trail/PlanRow.tsx` | built | P2 | |
| 54 | `tc-image` | Tool calls, every state | Image viewed | `features/thread/toolCalls.ts:309; features/thread/trail/blocks/Block.tsx:88` | built | P2 | |
| 55 | `tc-side-chat` | Tool calls, every state | Side chat | `features/thread/SideChatPanel.tsx` | built | P2 | |
| 56 | `tc-side-needs-you` | Tool calls, every state | Side chat, needs you | `features/thread/SideChatPanel.tsx; features/thread/ApprovalCard.tsx` | built | P2 | |
| 57 | `tc-phone-list` | Tool calls, every state | Phone: groups and rows | `missing` | missing | P2 | |
| 58 | `tc-phone-sheet` | Tool calls, every state | Phone: output in a sheet | `missing` | missing | P2 | |
| 59 | `tc-phone-needs-you` | Tool calls, every state | Phone: needs you | `missing` | missing | P2 | |
| 60 | `panel-diff` | Side panel and terminal | Diff | `features/panels/diff/DiffPanel.tsx` | built | P2 | |
| 61 | `panel-files` | Side panel and terminal | Files | `features/panels/FilePanel.tsx; features/ide/tools/CodeTools.tsx` | built | P2 | |
| 62 | `panel-browser` | Side panel and terminal | Browser | `features/panels/browser/BrowserPanel.tsx` | built | P2 | Engineer Designs v98, shell PR 1a |
| 63 | `panel-activity` | Side panel and terminal | Activity | `features/panels/activity/ActivityPanel.tsx:13` | built | P2 | Engineer Designs v98, shell PR 1a |
| 64 | `panel-side` | Side panel and terminal | Side chat | `features/thread/SideChatPanel.tsx` | built | P2 | Engineer Designs v98, shell PR 1a |
| 65 | `terminal` | Side panel and terminal | Terminal | `features/panels/terminal/TerminalDrawerBody.tsx:25` | built | P2 | |
| 66 | `pulls` | Pages | Pull requests | `features/pulls/list/PullsPage.tsx:42` | built | P2 | |
| 67 | `pull-detail` | Pages | Pull request | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 68 | `usage` | Pages | Usage | `features/usage/UsagePage.tsx:554` | built | P2 | |
| 69 | `tasks` | Pages | Scheduled tasks | `features/settings/scheduled-tasks/ScheduledTasks.tsx:597` | built | P2 | |
| 70 | `task-new` | Pages | New scheduled task | `features/settings/scheduled-tasks/ScheduledTasks.tsx:149` | built | P2 | |
| 71 | `pr-list-none` | Pull requests, every state | List: no pull requests | `features/pulls/list/PullsPage.tsx:258` | built | P2 | |
| 72 | `pr-list-loading` | Pull requests, every state | List: loading | `features/pulls/list/PullsPage.tsx:253` | built | P2 | |
| 73 | `pr-list-error` | Pull requests, every state | List: GitHub unreachable | `features/pulls/list/PullsPage.tsx:256` | built | P2 | |
| 74 | `pr-list-offline` | Pull requests, every state | List: offline | `features/pulls/list/PullStates.tsx:16` | built | P2 | |
| 75 | `pr-list-signedout` | Pull requests, every state | List: signed out of GitHub | `features/pulls/list/PullStates.tsx:86` | built | P2 | |
| 76 | `pr-list-filtered` | Pull requests, every state | List: filtered with no results | `features/pulls/list/PullsPage.tsx:258` | built | P2 | |
| 77 | `pr-list-running` | Pull requests, every state | List: checks running | `features/pulls/list/PullsPage.tsx:32,307` | built | P2 | |
| 78 | `pr-list-failed` | Pull requests, every state | List: checks failed | `features/pulls/list/PullsPage.tsx:32,307` | built | P2 | |
| 79 | `pr-list-review` | Pull requests, every state | List: review requested | `features/pulls/list/PullsPage.tsx:34` | built | P2 | |
| 80 | `pr-list-changes` | Pull requests, every state | List: changes requested | `features/pulls/list/PullsPage.tsx:316` | built | P2 | |
| 81 | `pr-list-approved` | Pull requests, every state | List: approved and ready to merge | `features/pulls/list/PullsPage.tsx:34` | built | P2 | |
| 82 | `pr-list-conflict` | Pull requests, every state | List: merge conflict | `features/pulls/list/PullRows.tsx:8 stateWord; test web/src/features/pulls/list/PullsCells.test.tsx "says Conflicts from the row's details instead of Ready to merge, and offers no Merge"` | built | P2 | |
| 83 | `pr-list-merged` | Pull requests, every state | List: merged | `features/pulls/list/PullsPage.tsx:28` | built | P2 | |
| 84 | `pr-list-closed` | Pull requests, every state | List: closed | `features/pulls/list/PullsPage.tsx:27` | built | P2 | |
| 85 | `pr-list-draft` | Pull requests, every state | List: draft | `features/pulls/list/PullsPage.tsx:155,302` | built | P2 | |
| 86 | `pr-detail-none` | Pull requests, every state | Detail: no pull request | `unverified: no pull request empty state found` | unverified | P2 | |
| 87 | `pr-detail-loading` | Pull requests, every state | Detail: loading | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 88 | `pr-detail-error` | Pull requests, every state | Detail: GitHub unreachable | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 89 | `pr-detail-offline` | Pull requests, every state | Detail: offline | `features/pulls/detail/PullDetailBlocks.tsx:393; features/pulls/detail/PullDetail.tsx:441` | built | P2 | |
| 90 | `pr-detail-signedout` | Pull requests, every state | Detail: signed out of GitHub | `features/pulls/detail/PullDetail.tsx:126` | built | P2 | |
| 91 | `pr-detail-filtered` | Pull requests, every state | Detail: files filter with no results | `features/pulls/detail/PullCode.tsx` | built | P2 | |
| 92 | `pr-detail-running` | Pull requests, every state | Detail: checks running | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 93 | `pr-detail-failed` | Pull requests, every state | Detail: checks failed | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 94 | `pr-detail-review` | Pull requests, every state | Detail: review requested | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 95 | `pr-detail-changes` | Pull requests, every state | Detail: changes requested | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 96 | `pr-detail-approved` | Pull requests, every state | Detail: approved and ready to merge | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 97 | `pr-detail-conflict` | Pull requests, every state | Detail: merge conflict | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 98 | `pr-detail-merged` | Pull requests, every state | Detail: merged | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 99 | `pr-detail-closed` | Pull requests, every state | Detail: closed | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 100 | `pr-detail-draft` | Pull requests, every state | Detail: draft | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 101 | `pr-detail-conversation` | Pull requests, every state | Detail: conversation with comments | `features/pulls/detail/PullConversation.tsx` | built | P2 | |
| 102 | `pr-detail-files` | Pull requests, every state | Detail: Files changed | `features/pulls/detail/PullCode.tsx` | built | P2 | |
| 103 | `pr-detail-checks` | Pull requests, every state | Detail: Checks with a log | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 104 | `pr-detail-merge-menu` | Pull requests, every state | Detail: merge options menu | `features/pulls/detail/PullDetail.tsx` | built | P2 | |
| 105 | `pr-detail-thread` | Pull requests, every state | Detail: thread linked to the pull request | `features/pulls/detail/PullLinkedCards.tsx; features/thread/PullChip.tsx` | built | P2 | |
| 106 | `pr-phone-list` | Pull requests, every state | Phone: Pull requests list | `missing` | missing | P2 | |
| 107 | `pr-phone-detail` | Pull requests, every state | Phone: pull request detail | `missing` | missing | P2 | |
| 108 | `s-general` | Settings | Settings · General | `features/settings/sections/GeneralSection.tsx:72` | built | P1 | |
| 109 | `s-appearance` | Settings | Settings · Appearance | `features/settings/pages/Appearance.tsx:281` | built | P1 | |
| 110 | `s-chat` | Settings | Settings · Chat | `features/settings/sections/ChatSection.tsx:10` | built | P1 | |
| 111 | `s-diffs` | Settings | Settings · Diffs & pull requests | `features/settings/sections/DiffsSection.tsx:27` | built | P1 | |
| 112 | `s-keys` | Settings | Settings · Keybindings | `features/settings/pages/Keybindings.tsx:12` | built | P1 | |
| 113 | `s-providers` | Settings | Settings · Providers | `features/settings/providers/Providers.tsx:412` | built | P1 | |
| 114 | `s-threads` | Settings | Settings · Threads | `features/settings/pages/Threads.tsx:60` | built | P1 | |
| 115 | `s-tasks` | Settings | Settings · Scheduled tasks | `features/settings/scheduled-tasks/ScheduledTasks.tsx:592` | built | P1 | |
| 116 | `s-projects` | Settings | Settings · Projects | `features/settings/projects/Projects.tsx:418` | built | P1 | |
| 117 | `s-source` | Settings | Settings · Source control | `features/settings/sections/SourceControlSection.tsx:14` | built | P1 | |
| 118 | `s-worktrees` | Settings | Settings · Worktrees | `features/settings/sections/WorktreesSection.tsx:38` | built | P1 | |
| 119 | `s-maintenance` | Settings | Settings · Maintenance | `features/settings/maintenance/Maintenance.tsx:405` | built | P1 | |
| 120 | `s-labs` | Settings | Settings · Labs | `features/settings/sections/LabsSection.tsx:6` | built | P1 | |
| 121 | `s-about` | Settings | Settings · About and updates | `features/settings/sections/AboutSection.tsx:110` | built | P1 | |
| 122 | `s-archive` | Settings | Settings · Archive | `features/settings/sections/ArchiveSection.tsx:17` | built | P1 | |
| 123 | `s-search` | Settings | Find a setting | `features/settings/SettingsPage.tsx:160; features/settings/settingsSearch.ts` | built | P1 | |
| 124 | `t-memory` | Tools | Memory | `features/memory/MemoryPage.tsx` | built | P3 | |
| 125 | `t-memory-detail` | Tools | A memory in detail | `features/memory/MemoryDrawer.tsx` | built | P3 | |
| 126 | `t-memory-forget` | Tools | Forget a memory | `features/memory/MemoryForgetDialog.tsx` | built | P3 | |
| 127 | `t-memory-states` | Tools | Memory: empty, offline and MCP | `features/memory/MemoryPage.tsx` | built | P3 | |
| 128 | `t-gate` | Tools | Review gate in a thread | `features/panels/gate/GatePanel.tsx` | built | P3 | |
| 129 | `t-gate-log` | Tools | Review gate history | `features/panels/gate/GateHistoryPage.tsx` | built | P3 | |
| 130 | `t-gate-settings` | Tools | Settings · Review gate | `missing` | missing | P3 | |
| 131 | `t-skills` | Tools | Skills library | `features/skills/SkillsPage.tsx; app/shell/routes.tsx` | built | P4 | |
| 132 | `t-skill` | Tools | A skill in detail | `features/skills/SkillsPage.tsx; app/shell/routes.tsx` | built | P4 | |
| 133 | `t-diagrams` | Tools | Diagrams | `missing` | missing | P4 | |
| 134 | `t-diagrams-new` | Tools | New diagram | `missing` | missing | P4 | |
| 135 | `t-audit-start` | Tools | Start a security audit | `features/tools/security/SecurityReviewStart.tsx; features/tools/security/SecurityReviewPage.tsx; app/shell/routes.tsx` | built | P5 | Route `#/security-review`; tested in `SecurityReviewPage.test.tsx` |
| 136 | `t-audit` | Tools | Security audit report | `features/tools/security/SecurityReviewReport.tsx; features/tools/security/SecurityReviewPage.tsx; app/shell/routes.tsx` | built | P5 | Route `#/security-review/{reportId}`; tested in `SecurityReviewPage.test.tsx` |
| 137 | `t-audit-finding` | Tools | A finding | `features/tools/security/SecurityReviewFinding.tsx; features/tools/security/SecurityReviewPage.tsx; app/shell/routes.tsx` | built | P5 | Route `#/security-review/{reportId}/findings/{findingId}`; tested in `SecurityReviewPage.test.tsx` |
| 138 | `t-inspect` | Tools | Inspect | `features/tools/inspect/InspectArtifactPage.tsx; app/shell/routes.tsx` | built | P5 | Route `#/inspect`; tested in `InspectArtifactPage.test.tsx` |
| 139 | `t-inspect-empty` | Tools | Inspect: empty and error | `features/tools/inspect/InspectArtifactPage.tsx; app/shell/routes.tsx` | built | P5 | Route `#/inspect`; tested in `InspectArtifactPage.test.tsx` |
| 140 | `t-phone` | Tools | Memory and review on a phone | `missing` | missing | P3 | |
| 141 | `x-diff-empty` | Side panel, every state | Diff: no changes | `features/panels/diff/DiffPanel.tsx:374` | built | P2 | |
| 142 | `x-diff-loading` | Side panel, every state | Diff: loading | `features/panels/diff/DiffPanel.tsx:365` | built | P2 | |
| 143 | `x-diff-error` | Side panel, every state | Diff: couldn't read changes | `features/panels/diff/DiffPanel.tsx:368` | built | P2 | |
| 144 | `x-diff-binary` | Side panel, every state | Diff: binary file | `features/panels/diff/FileView.tsx:115; features/panels/diff/diffModel.ts:148` | built | P2 | |
| 145 | `x-diff-huge` | Side panel, every state | Diff: huge file collapsed | `features/panels/diff/diffModel.ts:160; features/panels/diff/ChangedFiles.tsx` | built | P2 | |
| 146 | `x-diff-conflict` | Side panel, every state | Diff: conflict markers | `features/panels/diff/DiffPanel.tsx:384; features/panels/diff/DiffPatch.tsx:9` | built | P2 | |
| 147 | `x-diff-staged` | Side panel, every state | Diff: staged and unstaged | `features/panels/diff/DiffPanel.tsx (no staged/unstaged split found)` | missing | P2 | |
| 148 | `x-diff-comment` | Side panel, every state | Diff: comment on a line | `features/panels/diff/DiffPanel.tsx:154,253` | built | P2 | |
| 149 | `x-diff-search` | Side panel, every state | Diff: filter files | `features/panels/diff/DiffPanel.tsx:110` | built | P2 | |
| 150 | `x-diff-menu` | Side panel, every state | Diff: panel menu open | `features/panels/diff/ChangesHeader.tsx:58; features/panels/diff/DiffPanel.tsx:354` | built | P2 | |
| 151 | `x-diff-split` | Side panel, every state | Diff: split view, maximised | `features/panels/diff/DiffPanel.tsx:292; features/panels/diff/DiffPatch.tsx:53` | built | P2 | |
| 152 | `x-files-empty` | Side panel, every state | Files: nothing selected | `features/panels/files/FileTab.tsx:149` | built | P2 | |
| 153 | `x-files-loading` | Side panel, every state | Files: loading | `features/panels/files/FileTab.tsx:133` | built | P2 | |
| 154 | `x-files-error` | Side panel, every state | Files: folder can't be read | `features/panels/files/FileTab.tsx:113` | built | P2 | |
| 155 | `x-files-search` | Side panel, every state | Files: search in the tree | `features/ide/tools/CodeTools.tsx; features/panels/files/FileTab.tsx` | built | P2 | |
| 156 | `x-files-edit` | Side panel, every state | Files: unsaved edit | `features/panels/editor/EditorShell.tsx; features/panels/files/FileTab.tsx:119` | built | P2 | |
| 157 | `x-files-readonly` | Side panel, every state | Files: read-only file | `features/panels/files/FileTab.tsx:105` | built | P2 | |
| 158 | `x-files-large` | Side panel, every state | Files: large tree | `features/panels/files/FileTab.tsx:114` | built | P2 | |
| 159 | `x-files-menu` | Side panel, every state | Files: file menu open | `features/ide/tools/CodeTools.tsx` | built | P2 | |
| 160 | `x-browser-empty` | Side panel, every state | Browser: no page open | `features/panels/browser/BrowserPanel.tsx:480` | built | P2 | |
| 161 | `x-browser-loading` | Side panel, every state | Browser: loading a page | `unverified: no loading state found; the panel draws the streamed page` | unverified | P2 | |
| 162 | `x-browser-error` | Side panel, every state | Browser: page error | `features/panels/browser/BrowserPanel.tsx:893` | built | P2 | |
| 163 | `x-browser-offline` | Side panel, every state | Browser: offline | `features/panels/browser/BrowserPanel.tsx` | built | P2 | |
| 164 | `x-browser-console` | Side panel, every state | Browser: console open | `features/panels/browser/BrowserPanel.tsx` | missing | P2 | |
| 165 | `x-browser-device` | Side panel, every state | Browser: device size picker | `features/panels/browser/BrowserPanel.tsx:185` | built | P2 | |
| 166 | `x-browser-pick` | Side panel, every state | Browser: element picked | `features/panels/browser/BrowserPanel.tsx:151` | built | P2 | |
| 167 | `x-activity-empty` | Side panel, every state | Activity: nothing yet | `features/panels/activity/ActivityPanel.tsx:17` | built | P2 | |
| 168 | `x-activity-running` | Side panel, every state | Activity: running | `features/panels/activity/ActivityPanel.tsx:31` | built | P2 | |
| 169 | `x-activity-failed` | Side panel, every state | Activity: failed step with log | `features/panels/activity/ActivityPanel.tsx:35` | built | P2 | |
| 170 | `x-activity-filtered` | Side panel, every state | Activity: filtered | `features/panels/activity/ActivityPanel.tsx:7` | built | P2 | |
| 171 | `x-side-empty` | Side panel, every state | Side chat: empty | `features/thread/SideChatPanel.tsx` | built | P2 | |
| 172 | `x-side-streaming` | Side panel, every state | Side chat: answering | `features/thread/SideChatPanel.tsx:16` | built | P2 | |
| 173 | `x-side-error` | Side panel, every state | Side chat: error | `features/thread/SideChatPanel.tsx:16` | built | P2 | |
| 174 | `x-gate-running` | Side panel, every state | Review gate: reviewing | `features/panels/gate/TaskGateBar.tsx (pending checks)` | built | P3 | |
| 175 | `x-gate-passed` | Side panel, every state | Review gate: passed | `features/panels/gate/GatePanel.tsx (passed checks)` | built | P3 | |
| 176 | `x-gate-selected` | Side panel, every state | Review gate: finding opened | `features/panels/gate/GatePanel.tsx (finding fixture only)` | unverified | P3 | |
| 177 | `x-gate-error` | Side panel, every state | Review gate: couldn't run | `features/panels/gate/GatePanel.tsx (reviewer failure fixture only)` | unverified | P3 | |
| 178 | `x-panel-collapsed` | Side panel, every state | Panel: collapsed | `features/thread/ThreadView.tsx:345` | built | P1 | |
| 179 | `x-panel-resized` | Side panel, every state | Panel: resized | `features/panels/PanelHost.tsx:112` | built | P1 | |
| 180 | `x-panel-maximised` | Side panel, every state | Panel: maximised | `features/panels/PanelHost.tsx:245` | built | P1 | |
| 181 | `x-panel-tabs-more` | Side panel, every state | Panel: tabs overflow | `features/panels/PanelHost.tsx:220` | built | P1 | |
| 182 | `x-panel-offline` | Side panel, every state | Panel: offline | `features/panels/PanelHost.tsx:548` | built | P1 | |
| 183 | `x-chat-streaming` | Threads, every state | Reply streaming, with stop | `features/thread/composer/ComposerExtras.tsx:129; features/thread/items.tsx:208` | built | P2 | |
| 184 | `x-chat-interrupted` | Threads, every state | Interrupted, then resumed | `features/thread/ThreadView.tsx:167` | built | P2 | |
| 185 | `x-chat-code` | Threads, every state | Long code block with copy | `features/content/code/CodeBlock.tsx:44` | built | P2 | |
| 186 | `x-chat-attach` | Threads, every state | Attached files and images | `features/thread/composer/Composer.tsx:70; features/thread/SentFiles.tsx` | built | P2 | |
| 187 | `x-chat-tool` | Threads, every state | Tool call expanded | `features/thread/items.tsx:190` | built | P2 | |
| 188 | `x-chat-error` | Threads, every state | Error with retry | `features/thread/ThreadBanners.tsx:70` | built | P2 | |
| 189 | `x-chat-ratelimit` | Threads, every state | Rate limited, with time to wait | `features/thread/ThreadBanners.tsx:19` | built | P2 | |
| 190 | `x-chat-context` | Threads, every state | Context nearly full | `features/thread/composer/ComposerExtras.tsx:30` | built | P2 | |
| 191 | `x-chat-compacting` | Threads, every state | Compacting the thread | `features/thread/composer/ComposerExtras.tsx:53` | built | P2 | |
| 192 | `x-chat-model-switch` | Threads, every state | Model switched mid-thread | `product/timeline/projection.ts:133` | built | P2 | |
| 193 | `x-chat-edit` | Threads, every state | Edit a message and branch | `features/thread/MessageActions.tsx:81,94` | built | P2 | |
| 194 | `x-chat-message-menu` | Threads, every state | Message actions | `features/thread/MessageActions.tsx:41` | built | P2 | |
| 195 | `x-chat-long` | Threads, every state | Very long thread, jump to latest | `features/thread/Transcript.tsx:218` | built | P2 | |
| 196 | `x-chat-offline` | Threads, every state | Offline composer, queued message | `features/thread/composer/Composer.tsx (no offline composer or queued-offline state found)` | missing | P2 | |
| 197 | `x-chat-slash` | Threads, every state | Slash command results | `features/thread/composer/Composer.tsx:243` | built | P2 | |
| 198 | `x-chat-slash-none` | Threads, every state | Slash command with no match | `features/thread/composer/Composer.tsx:170 (the menu closes; no no-match state is drawn)` | missing | P2 | |
| 199 | `x-chat-mention` | Threads, every state | @-mention file picker | `features/thread/composer/Composer.tsx:232` | built | P2 | |
| 200 | `x-chat-voice` | Threads, every state | Voice dictation | `features/thread/composer/Composer.tsx (no voice dictation found)` | missing | P2 | |
| 201 | `x-chat-suggest` | Threads, every state | Empty thread, ready to start | `features/onboarding/DraftView/index.tsx` | built | P2 | |
| 202 | `x-chat-archived` | Threads, every state | Archived thread, read-only | `features/thread/ThreadStates.tsx:46; features/settings/sections/ArchiveSection.tsx:17` | built | P2 | |
| 203 | `x-term-tabs` | Terminal, every state | Terminal: several tabs | `features/panels/terminal/TerminalDrawerBody.tsx:101` | built | P2 | |
| 204 | `x-term-running` | Terminal, every state | Terminal: a running process | `features/panels/terminal/TerminalPanel.tsx:207` | built | P2 | |
| 205 | `x-term-failed` | Terminal, every state | Terminal: a failed command | `features/panels/terminal/TerminalPanel.tsx:42` | built | P2 | |
| 206 | `x-term-search` | Terminal, every state | Terminal: search in output | `features/panels/terminal/TerminalDrawerBody.tsx:102` | built | P2 | |
| 207 | `x-term-split` | Terminal, every state | Terminal: split panes | `features/panels/terminal/TerminalDrawerBody.tsx:125` | built | P2 | |
| 208 | `x-term-menu` | Terminal, every state | Terminal: tab menu | `features/panels/terminal/TerminalDrawerBody.tsx:179` | built | P2 | |
| 209 | `x-term-agent` | Terminal, every state | Terminal: started by the agent | `features/panels/terminal/TerminalDrawerBody.tsx:138; features/panels/terminal/TerminalPanel.tsx:76` | built | P2 | |
| 210 | `x-term-ended` | Terminal, every state | Terminal: process ended | `features/panels/terminal/TerminalPanel.tsx:207` | built | P2 | |
| 211 | `x-term-maximised` | Terminal, every state | Terminal: maximised | `features/thread/ThreadView.tsx:402` | built | P2 | |
| 212 | `x-term-closed` | Terminal, every state | Terminal: closed | `features/thread/ThreadView.tsx:282` | built | P2 | |
| 213 | `x-phone-stream` | Phone, more | Phone: streaming and offline | `missing` | missing | P2 | |
| 214 | `x-phone-panel` | Phone, more | Phone: Diff and checks | `missing` | missing | P2 | |
| 215 | `update` | Updates, dialogs and toasts | Updates | `features/workspace/app-chrome/Updates.tsx:275` | built | P1 | |
| 216 | `quit` | Updates, dialogs and toasts | Quit while agents run | `features/workspace/app-chrome/QuitConfirmation.tsx:17` | built | P1 | |
| 217 | `toasts` | Updates, dialogs and toasts | Toasts and dialogs | `product/ui/Toasts.tsx:6; ui/Dialog.tsx` | built | P1 | |
| 218 | `account` | Orbyn account and other devices | Sign in to Orbyn | `features/account/SignInCard.tsx; features/settings/SettingsPage.tsx:66` | built | Later | |
| 219 | `connect-planner` | Orbyn account and other devices | Connect Orbyn Planner | `features/platform/ConnectPlanner.tsx` | preview-only | Later | |
| 220 | `pair-phone` | Orbyn account and other devices | Remote access and pairing | `features/platform/PairPhone.tsx` | preview-only | P2 | |
| 221 | `phone` | Orbyn account and other devices | On a phone | `features/platform/PhoneView.tsx` | preview-only | P2 | |
| 222 | `conn-defs` | Connection states | Connection states: the four definitions | `none found (conn-defs frame only)` | missing | P1 | |
| 223 | `conn-compare` | Connection states | Connection states side by side | `none found (conn-compare frame only)` | missing | P1 | |
| 224 | `conn-service-down` | Connection states | Can't reach the Orbyn service | `features/thread/ConnectionStatus.tsx:30` | built | P1 | |
| 225 | `conn-service-restart` | Connection states | Restarting the Orbyn service | `features/thread/ConnectionStatus.tsx:30` | built | P1 | |
| 226 | `conn-remote` | Connection states | Paired machine offline | `features/platform/PhoneOffline.tsx (preview only)` | preview-only | P2c | |
| 227 | `panel-empty` | Side panel and terminal | Side panel: no tabs | `features/panels/strip/PanelEmpty.tsx; features/panels/PanelHost.tsx` | built | P3 | Engineer Designs v98, shell PR 1a |
| 228 | `panel-launcher-menu` | Side panel and terminal | Side panel: the + launcher | `features/panels/PanelHost.tsx; features/panels/strip/tabs.ts; features/panels/strip/launcher.tsx` | built | P3 | Engineer Designs v98, shell PR 1a: Review and comments and Open file… are in the launcher, Open file… with its configured key; Crew views is drawn Planned and shut; no Files entry, since the left-bar explorer opens files as tabs. The Crew Review queue is a separate preview-only screen |
| 229 | `panel-tab-menu` | Side panel and terminal | Side panel: tab menu | `features/panels/PanelHost.tsx` | built | P3 | Engineer Designs v98, shell PR 1a |
| 230 | `panel-tabs-single` | Side panel and terminal | Side panel tabs: one tab | `features/panels/PanelHost.tsx` | built | P3 | Engineer Designs v98, shell PR 1a |
| 231 | `panel-tabs-drag` | Side panel and terminal | Side panel tabs: drag to reorder | `features/panels/strip/tabDrag.ts` | built | P3 | Engineer Designs v98, shell PR 1a |

## Motion (85)

differs: 26, missing: 31, n/a: 28.

Rows with status `n/a` belong to another Orbyn app and have no Engineering screen; they stay listed so the count is whole.

| n | section | title | property | duration | easing | reduced motion | component | status | phase | Proof |
|---|---|---|---|---|---|---|---|---|---|---|
| 1 | `tokens` | Motion tokens | transform scaleX | fast 150ms, base 200ms, page 240ms, slow 300ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | bars fill and empty with a fade, no scaling | `web/src/styles/tokens.css:113-117` | differs | P1 | |
| 2 | `button` | Button states | background-color, box-shadow (focus ring), transform scale(.97) on press | fast 150ms | cubic-bezier(.4,0,.2,1) | colour and ring only, no scale | `web/src/ui/controls.tsx; web/src/styles/base.css:214 .btn` | differs | P1 | |
| 3 | `toggle` | Toggle switch | knob transform translateX(14px), track background-color | fast 150ms | cubic-bezier(.2,.8,.2,1) | track colour changes; the knob jumps without sliding | `web/src/styles/base.css:152-170 input[role=switch]` | differs | P1 | |
| 4 | `checkbox` | Checkbox tick | background-color, border-color, tick opacity and scale .4 to 1 | fast 150ms | cubic-bezier(.2,.8,.2,1) | box fills and the tick fades in at full size | `n/a (Planner only)` | n/a | Not this app | |
| 5 | `segmented` | Segmented control | thumb transform translateX, label color | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1) | thumb jumps to the segment, label colour fades | `web/src/ui/Segmented.tsx; web/src/styles/pages.css:191-212 .segmented` | missing | P1 | |
| 6 | `tabs` | Tabs and underline | underline transform translateX; pane opacity and translateY 6px | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | underline jumps; pane cross-fades only | `n/a (Account only)` | n/a | Not this app | |
| 7 | `pill` | Pill filters | background-color, color, transform scale(.97) on press | fast 150ms | cubic-bezier(.4,0,.2,1) | colour only, no scale | `n/a (Notes only)` | n/a | Not this app | |
| 8 | `input` | Input focus | border-color, box-shadow (3px ring) | fast 150ms | cubic-bezier(.4,0,.2,1) | same colour change, nothing else moves | `web/src/styles/base.css:121 input/textarea/select:focus-visible; web/src/styles/composer.css:184 .composer-box` | missing | P1 | |
| 9 | `inputerr` | Error reveal | border-color; message opacity and translateY -4px to 0; no shake, no height change | fast 150ms, base 200ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | message fades, no offset | `web/src/features/onboarding/SignIn.tsx; web/src/styles/composer.css:40 .notice-error` | missing | P1 | |
| 10 | `select` | Select open | menu opacity, translateY -4px, scale .98 from the trigger; chevron rotate 180deg | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | menu fades; chevron flips without turning | `native <select> (base.css:123 focus style); custom menu is ui/Menu.tsx` | missing | P1 | |
| 11 | `menu` | Menu open and close | opacity, transform translateY -4px and scale .98 from the trigger corner | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | opacity only, 150ms | `web/src/ui/Menu.tsx; web/src/styles/base.css:772 .popup-menu` | differs | P1 | |
| 12 | `palette` | Launcher search | scrim opacity; panel opacity and translateY -8px; results opacity, translateY to the next slot | base 200ms, exit 140ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | panel and scrim fade; rows fade out and close up | `web/src/features/workspace/palette/CommandPalette.tsx:222 (bare <dialog class=palette>); web/src/styles/base.css:988 .palette` | missing | P1 | |
| 13 | `tooltip` | Tooltip delay | opacity, translateY -2px to 0 | fast 150ms, exit 105ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | opacity only, same delay | `web/src/styles/base.css:845 .hover-card (ThreadRow.tsx:116, features/content/markdown/PullLinkPreview.tsx:112); native title= elsewhere (ui/controls.tsx:74)` | differs | P1 | |
| 14 | `context` | Context menu | opacity, translateY -4px and scale .98 from the pointer position | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | opacity only | `web/src/ui/Menu.tsx; features/workspace/palette/ProjectFilter.tsx:126 (via ui/Menu.tsx)` | differs | P1 | |
| 15 | `modal` | Modal and scrim | scrim opacity; dialog opacity, translateY 8px to 0, scale .98 to 1 | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | scrim and dialog fade only | `web/src/ui/Dialog.tsx; web/src/styles/base.css:547-562 .dialog` | differs | P1 | |
| 16 | `confirm` | Confirm a destructive action | dialog and scrim as the modal; row opacity, siblings translateY one slot; toast translateY 12px | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | dialog fades; row fades out and the list closes up at once | `web/src/ui/Dialog.tsx; web/src/styles/base.css:547-562 .dialog; web/src/product/ui/Toasts.tsx; web/src/styles/base.css:925 .toast` | differs | P1 | |
| 17 | `sheet` | Phone bottom sheet | sheet translateY 100% to 0; scrim opacity; drag follows the pointer 1:1 | slow 300ms, exit 210ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | sheet and scrim fade; drag still works | `missing (no bottom sheet; dialogs are centred)` | missing | P1 | |
| 18 | `sidepanel` | Side panel slide | panel transform translateX 100% to 0; content does not reflow | slow 300ms, exit 210ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | panel fades in place, no travel | `web/src/features/panels/PanelHost.tsx:209; web/src/styles/thread-panels.css:239-251 .context; web/src/product/panels/panelAnimations.ts` | differs | P1 | |
| 19 | `sidetabs` | Side panel tabs | tab background-color and color; content opacity cross-fade | fast 150ms, exit 105ms | cubic-bezier(.4,0,.2,1), exit cubic-bezier(.2,.8,.2,1) | colour and fade only, same as full motion | `web/src/styles/thread-panels.css:289-379 .ptab/.surface-tab; features/panels/PanelHost.tsx` | missing | P1 | |
| 20 | `sidetabs` | Side panel tabs | tab flex-basis, max-width and padding to 0, opacity out; neighbours slide in as it collapses (one small strip, layout) | base 200ms | cubic-bezier(.4,0,.2,1) | tab disappears at once, content fades | `web/src/features/panels/PanelHost.tsx; web/src/styles/thread-panels.css:330 .surface-tab` | missing | P1 | |
| 21 | `sidetabs` | Side panel tabs | tab flex-basis, max-width and padding from 0 to full, opacity in | base 200ms | cubic-bezier(.2,.8,.2,1) | tab appears at once, content fades | `web/src/features/panels/PanelHost.tsx; web/src/styles/thread-panels.css:330 .surface-tab` | missing | P1 | |
| 22 | `sidetabs` | Side panel tabs | dragged tab lifts (translateY -2px, shadow) and follows the pointer; the others transform translateX one tab width | fast 150ms | cubic-bezier(.2,.8,.2,1) | tab order changes at once; no lift or slide | `n/a (Engineering has no tab drag-reorder; PanelHost has no drag handlers)` | n/a | Not this app | |
| 23 | `termdrawer` | Terminal drawer | drawer transform translateY 100% to 0 over the thread | slow 300ms, exit 210ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | drawer fades in place | `web/src/features/thread/ThreadView.tsx:277-286 TerminalDrawer; web/src/styles/thread-panels.css:214 .drawer` | missing | P2 | |
| 24 | `settings` | Settings navigation | highlight transform translateY; pane opacity and translateY 6px to 0 | base 200ms, page 240ms, exit 170ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | highlight jumps; pane cross-fades | `web/src/features/settings/SettingsPage.tsx` | missing | P1 | |
| 25 | `toast` | Toasts | opacity, translateY 12px to 0; older toasts translateY up one slot | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | toasts fade and stack without moving | `web/src/product/ui/Toasts.tsx; web/src/styles/base.css:925 .toast` | differs | P1 | |
| 26 | `banner` | Banner | opacity, translateY -8px to 0 in a reserved slot, nothing below shifts | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | banner fades in place | `web/src/styles/base.css:506 .banner` | missing | P1 | |
| 27 | `spinner` | Spinner | spinner opacity; rotate 360deg loop, linear 900ms | fast 150ms, wait 400ms | cubic-bezier(.4,0,.2,1) | static ring, no rotation | `web/src/styles/base.css:647 .spin (Loader2 in items.tsx:265, SubagentBar.tsx:24, Updates.tsx:95)` | differs | P1 | |
| 28 | `skeleton` | Skeleton to content | skeleton opacity; content opacity | fast 150ms, base 200ms, exit 105ms, wait 400ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | same fades | `web/src/product/ui/states.tsx; web/src/styles/base.css:447-453 .skeleton` | differs | P1 | |
| 29 | `progress` | Progress bar | fill transform scaleX from the left; colour blue while running, green when done | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1) | fill jumps to each value | `web/src/styles/shell.css:1250-1265 .quit-progress (hold-to-quit bar only); update install progress is a text line (features/settings/providers/engineUpdates.tsx:80)` | differs | P1 | |
| 30 | `syncline` | Sync line | label opacity cross-fade; colour from the label's own state | fast 150ms, exit 105ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | same cross-fade | `n/a (Planner only)` | n/a | Not this app | |
| 31 | `status` | Status labels | label opacity cross-fade; background and text colour per state | fast 150ms, exit 105ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | same cross-fade | `web/src/ui/controls.tsx:116 .pill; web/src/styles/base.css:721 .status-dot` | missing | P1 | |
| 32 | `checkoff` | Task check-off | tick opacity and scale; strike transform scaleX; row opacity; row translateY to Done after a 1.5s pause with Undo | fast 150ms, base 200ms, slow 300ms | cubic-bezier(.2,.8,.2,1) | tick and strike appear; row fades and reappears in Done | `n/a (Planner only)` | n/a | Not this app | |
| 33 | `additem` | Add an item | new row opacity and translateY -6px to 0; rows below translateY one slot | base 200ms | cubic-bezier(.2,.8,.2,1) | new row fades in; rows jump one slot | `n/a (Planner only)` | n/a | Not this app | |
| 34 | `delete` | Delete with collapse | row opacity; siblings translateY one slot up at the same moment | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | row fades; list closes up at once | `n/a (Planner only)` | n/a | Not this app | |
| 35 | `reorder` | Drag reorder | lifted row scale 1.02 with shadow; row follows the pointer 1:1; neighbours translateY one slot; settles into place | fast 150ms, base 200ms | cubic-bezier(.2,.8,.2,1) | no scale; row snaps into its slot | `n/a (Planner only)` | n/a | Not this app | |
| 36 | `board` | Board card between lanes | card translate between lanes; lift scale 1.03 and shadow; cards below move one slot | slow 300ms, fast 150ms, base 200ms | cubic-bezier(.2,.8,.2,1) | card appears in its new lane without travel | `n/a (Planner only)` | n/a | Not this app | |
| 37 | `calcreate` | Calendar drag and resize | event block transform scaleY from the top edge (label does not scale); label opacity | fast 150ms | cubic-bezier(.2,.8,.2,1) | block steps to its size, label fades in | `n/a (Planner only)` | n/a | Not this app | |
| 38 | `calview` | Month and week views | thumb transform translateX; view opacity and translateY 6px to 0 | base 200ms, page 240ms, exit 170ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | views cross-fade only | `n/a (Planner only)` | n/a | Not this app | |
| 39 | `notelist` | Note list to editor | selection background-color; editor opacity | fast 150ms, exit 105ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | same fades | `n/a (Notes only)` | n/a | Not this app | |
| 40 | `search` | Search filtering | non-matching rows opacity; matching rows translateY into the freed slots | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | rows fade; matches jump up | `n/a (Notes only)` | n/a | Not this app | |
| 41 | `send` | Send a message | message opacity and translateY 8px to 0 from the composer; composer text cleared | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1) | message fades in; no travel | `web/src/features/thread/composer/Composer.tsx:960-975 .send-btn; web/src/styles/composer.css:319` | missing | P2 | |
| 42 | `stream` | Streaming text | each word opacity 0 to 1; send and stop icons cross-fade | fast 150ms | cubic-bezier(.2,.8,.2,1) | text appears whole in one fade | `web/src/features/thread/styles/thread-core.css .caret; features/thread/composer/Composer.tsx:960-975` | missing | P2 | |
| 43 | `steps` | Agent step trail | step opacity and translateY 8px to 0; spinner to tick cross-fade | fast 150ms, base 200ms | cubic-bezier(.2,.8,.2,1) | steps fade in; icons cross-fade | `web/src/features/thread/timeline/items.tsx:265; web/src/features/thread/styles/thread-markdown.css .trace[data-live]::after` | missing | P2 | |
| 44 | `approval` | Approval card | card opacity and translateY 8px to 0; amber to neutral background and border; content cross-fade | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | card and content fade only | `web/src/features/thread/timeline/items.tsx; web/src/styles/thread-ask.css:69 .approval` | missing | P2 | |
| 45 | `question` | Question card | card as an approval; option background-color; question to answer cross-fade | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | fades only | `web/src/features/thread/timeline/items.tsx (question card)` | missing | P2 | |
| 46 | `plan` | Plan proposed | card opacity and translateY 8px to 0; status and button cross-fade; step tick | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | fades only | `web/src/features/thread/timeline/items.tsx (plan card)` | missing | P2 | |
| 47 | `subagents` | Subagent chips | chip opacity and translateY 8px to 0; spinner to tick cross-fade | fast 150ms | cubic-bezier(.2,.8,.2,1) | chips fade in together | `web/src/features/thread/prompts/SubagentBar.tsx:24` | missing | P2 | |
| 48 | `composer` | Composer grow | one-line and three-line shells cross-fade; the thread translateY by the extra height; no height animation | fast 150ms, base 200ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | shells cross-fade; thread jumps | `web/src/features/thread/composer/Composer.tsx; web/src/styles/composer.css:184 .composer-box` | missing | P2 | |
| 49 | `threadswitch` | Thread switch | thread background-color; conversation opacity (frequent action, no travel) | fast 150ms, exit 105ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | same fades | `web/src/features/workspace/sidebar/ThreadRow.tsx; web/src/styles/shell.css:309 .thread-row` | differs | P2 | |
| 50 | `toolcalls` | Tool calls in a thread | group, command and extra-output rows height (grid 0fr to 1fr) and opacity; rows below are pushed, never overlapped; streamed lines opacity | base 200ms, exit 140ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | rows open and close at once, lines and content fade | `web/src/ui/Collapsible.tsx; web/src/styles/base.css:752 .collapsible-panel (used by items.tsx:98,201,333)` | differs | P2 | |
| 51 | `hunk` | Diff hunk expand | revealed lines opacity; the lines below translateY by the revealed height | base 200ms, slow 300ms | cubic-bezier(.2,.8,.2,1) | lines fade in; the block below jumps | `web/src/features/panels/diff/DiffPanel.tsx` | missing | P2 | |
| 52 | `review` | Review-gate findings | finding opacity and translateY 8px to 0 as each check reports; gate label cross-fade | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1) | rows fade in as they arrive | `missing (no review-gate UI found in styles/*.css or components by grep)` | missing | P3 | |
| 53 | `slash` | Notes slash menu | menu opacity, translateY -4px and scale .98 from the caret; items fade as the query narrows; inserted block opacity | base 200ms, exit 140ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | menu and block fade only | `web/src/features/thread/composer/Composer.tsx (mention menu); web/src/styles/base.css:1138 .mention-menu` | differs | P1 | |
| 54 | `linkchip` | Link chip insert | pasted text opacity out; chip opacity and scale .96 to 1 in the same spot | fast 150ms, exit 105ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | cross-fade without scale | `n/a (Notes only)` | n/a | Not this app | |
| 55 | `saveind` | Save indicator | label opacity cross-fade; spinner rotates while saving | fast 150ms, exit 105ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | same cross-fade, static ring | `n/a (Notes only)` | n/a | Not this app | |
| 56 | `flip` | Study card flip | card face opacity and scale .98 to 1 (2D swap, no rotation) | fast 150ms, exit 105ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | plain cross-fade, no scale | `n/a (Notes only)` | n/a | Not this app | |
| 57 | `habit` | Habit check | fill background-color; tick opacity; press scale .92 to 1; streak text cross-fade | fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | fill and tick fade, no scale | `n/a (Journal only)` | n/a | Not this app | |
| 58 | `scrub` | Timeline scrub | playhead transform translateX; follows the pointer 1:1 while dragging, eases on a click or key step | fast 150ms | cubic-bezier(.2,.8,.2,1) | playhead jumps; time label updates | `n/a (Studio only)` | n/a | Not this app | |
| 59 | `clip` | Clip select and trim | selection box-shadow; handle opacity; clip body transform scaleX from the left (label does not scale) | fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | outline and handle fade; body steps | `n/a (Studio only)` | n/a | Not this app | |
| 60 | `exportq` | Export queue | progress transform scaleX; status label opacity cross-fade; blue while rendering, green when done | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1) | fill jumps; labels cross-fade | `n/a (Studio only)` | n/a | Not this app | |
| 61 | `feedprev` | Feed preview update | caption and overlay opacity cross-fade; confirmation chip opacity | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | same cross-fades | `n/a (Studio only)` | n/a | Not this app | |
| 62 | `booking` | Booking slot pick | slot background-color, press scale .97; summary opacity and translateY 8px to 0; button spinner after 400ms | fast 150ms, base 200ms, wait 400ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | colour and fades only | `n/a (Planner only)` | n/a | Not this app | |
| 63 | `signin` | Approve a sign-in | button spinner opacity after 400ms; card content cross-fade | fast 150ms, wait 400ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | same cross-fade, static ring | `n/a (Account only)` | n/a | Not this app | |
| 64 | `consent` | Consent allow | toggle knob translateX; button spinner after 400ms; card content cross-fade | fast 150ms, wait 400ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | same cross-fade, static ring | `n/a (Account only)` | n/a | Not this app | |
| 65 | `update` | Launcher update progress | progress transform scaleX; button, bar and caption opacity cross-fade; blue while downloading | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | fill jumps; labels cross-fade | `web/src/features/workspace/app-chrome/Updates.tsx:95,296; web/src/features/settings/providers/engineUpdates.tsx:80` | missing | P1 | |
| 66 | `sidenav` | Sidebar select | highlight transform translateY; label color; title opacity | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | highlight jumps; colour and title fade | `web/src/features/workspace/sidebar/Sidebar.tsx; web/src/styles/shell.css:309 .thread-row` | differs | P1 | |
| 67 | `pagechange` | Page change | outgoing opacity; incoming opacity and translateY 6px to 0 | exit 170ms, page 240ms | cubic-bezier(.4,0,.2,1), exit cubic-bezier(.2,.8,.2,1) | plain cross-fade | `web/src/app/shell/Shell.tsx; product/panels/panelAnimations.ts:19-31` | missing | P1 | |
| 68 | `pushpop` | Phone push and pop | pushed screen transform translateX 100% to 0; the screen below stays still | page 240ms, exit 170ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | screen fades in place | `missing (no push/pop; narrow layout swaps views, thread.css:1722-1733)` | missing | P1 | |
| 69 | `tabbar` | Tab bar switch | indicator transform translateX; label colour; screen opacity (frequent, no travel) | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | indicator jumps; colour and screen fade | `n/a (no phone tab bar in the web app; only PreviewScreens.tsx mock)` | n/a | Not this app | |
| 70 | `collapse` | Sidebar to drawer | drawer transform translateX -100% to 0; scrim opacity | slow 300ms, exit 210ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | drawer and scrim fade in place | `web/src/styles/shell.css:651-657 [data-panel-motion=on] .sidebar; web/src/product/panels/panelAnimations.ts` | differs | P1 | |
| 71 | `themes` | Theme switch | background-color, color, border-color, box-shadow on every surface | fast 150ms | cubic-bezier(.4,0,.2,1) | same colour change (it is not movement) | `web/src/styles/themes.ts; product/state/ui/store.ts; app/App.tsx:48` | missing | P1 | |
| 72 | `reduced` | Reduced motion | opacity, transform translateY -4px and scale .98 from the trigger corner | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | opacity only, 150ms | `web/src/ui/Menu.tsx; web/src/styles/base.css:772 .popup-menu` | differs | P1 | |
| 73 | `reduced` | Reduced motion | opacity, transform translateY -4px and scale .98 from the trigger corner | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | opacity only, 150ms | `web/src/ui/Menu.tsx; web/src/styles/base.css:772 .popup-menu` | differs | P1 | |
| 74 | `reduced` | Reduced motion | scrim opacity; dialog opacity, translateY 8px to 0, scale .98 to 1 | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | scrim and dialog fade only | `web/src/ui/Dialog.tsx; web/src/styles/base.css:547-562 .dialog` | differs | P1 | |
| 75 | `reduced` | Reduced motion | scrim opacity; dialog opacity, translateY 8px to 0, scale .98 to 1 | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | scrim and dialog fade only | `web/src/ui/Dialog.tsx; web/src/styles/base.css:547-562 .dialog` | differs | P1 | |
| 76 | `reduced` | Reduced motion | panel transform translateX 100% to 0; content does not reflow | slow 300ms, exit 210ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | panel fades in place, no travel | `web/src/features/panels/PanelHost.tsx:209; web/src/styles/thread-panels.css:239-251 .context; web/src/product/panels/panelAnimations.ts` | differs | P2 | |
| 77 | `reduced` | Reduced motion | panel transform translateX 100% to 0; content does not reflow | slow 300ms, exit 210ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | panel fades in place, no travel | `web/src/features/panels/PanelHost.tsx:209; web/src/styles/thread-panels.css:239-251 .context; web/src/product/panels/panelAnimations.ts` | differs | P2 | |
| 78 | `reduced` | Reduced motion | opacity, translateY 12px to 0; older toasts translateY up one slot | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | toasts fade and stack without moving | `web/src/product/ui/Toasts.tsx; web/src/styles/base.css:925 .toast` | differs | P1 | |
| 79 | `reduced` | Reduced motion | opacity, translateY 12px to 0; older toasts translateY up one slot | base 200ms, exit 140ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | toasts fade and stack without moving | `web/src/product/ui/Toasts.tsx; web/src/styles/base.css:925 .toast` | differs | P1 | |
| 80 | `reduced` | Reduced motion | tick opacity and scale; strike transform scaleX; row opacity; row translateY to Done after a 1.5s pause with Undo | fast 150ms, base 200ms, slow 300ms | cubic-bezier(.2,.8,.2,1) | tick and strike appear; row fades and reappears in Done | `n/a (Planner only)` | n/a | Not this app | |
| 81 | `reduced` | Reduced motion | tick opacity and scale; strike transform scaleX; row opacity; row translateY to Done after a 1.5s pause with Undo | fast 150ms, base 200ms, slow 300ms | cubic-bezier(.2,.8,.2,1) | tick and strike appear; row fades and reappears in Done | `n/a (Planner only)` | n/a | Not this app | |
| 82 | `reduced` | Reduced motion | card opacity and translateY 8px to 0; amber to neutral background and border; content cross-fade | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | card and content fade only | `web/src/features/thread/timeline/items.tsx; web/src/styles/thread-ask.css:69 .approval` | missing | P2 | |
| 83 | `reduced` | Reduced motion | card opacity and translateY 8px to 0; amber to neutral background and border; content cross-fade | base 200ms, fast 150ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | card and content fade only | `web/src/features/thread/timeline/items.tsx; web/src/styles/thread-ask.css:69 .approval` | missing | P2 | |
| 84 | `reduced` | Reduced motion | sheet translateY 100% to 0; scrim opacity; drag follows the pointer 1:1 | slow 300ms, exit 210ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | sheet and scrim fade; drag still works | `missing (no bottom sheet; dialogs are centred)` | missing | P1 | |
| 85 | `reduced` | Reduced motion | sheet translateY 100% to 0; scrim opacity; drag follows the pointer 1:1 | slow 300ms, exit 210ms | cubic-bezier(.2,.8,.2,1), exit cubic-bezier(.4,0,.2,1) | sheet and scrim fade; drag still works | `missing (no bottom sheet; dialogs are centred)` | missing | P1 | |

## Performance budgets

The repository had no performance budgets, so these are the budgets from the build
brief:

- Every designed animation holds 60 fps with no dropped frames.
- Input to paint stays under 100 ms for typing, clicks and tab switches.
- Web INP stays under 200 ms, LCP under 2.5 s and CLS under 0.1.
- Long threads, terminal output and lists stay smooth at 10,000 items.
- Nothing is slower than the baseline below.

### Baseline on `main`

Measured on 5 December 2026 on `main` at `72ebe730c`, with the production web build
against a debug `orbynd` on seeded threads, using `web/e2e/real/perf-baseline.spec.ts`
and `web/playwright.perf.config.ts` (`PERF_TURNS=40` for 2,000 items, `200` for
10,000). Both ran headless Chromium on the shared Linux build box (32 cores, WSL2).
The box also runs other agents' work, so it was under shared load: load average 11.9
before the first run, 17.4 at the end of the 2,000-item run and 13.2 at the end of
the 10,000-item run (1-minute figures). Each run was done once, 2,000 items first,
so treat single figures as indicative, not exact. The 7 November 2026 figures, from
before the virtualised thread list (#321) and the startup layout-shift fix (d4fb9182a),
are kept in the "7 Nov" columns. That run was on a different machine and also under
heavy load.

Startup and idle (the 2,000-item run; the 10,000-item run repeated it with the same
result: first usable 193 ms, LCP 380 ms, CLS 0.0001, heap 5.6 MB):

| Measure | Now | 7 Nov | Budget |
|---|---|---|---|
| First usable, median of 5 | 194 ms | 1981 ms | none set |
| LCP, median of 5 | 396 ms | 2020 ms | under 2500 ms (met) |
| CLS, max of 5 | 0.0001 | 0.5108 | under 0.1 (met) |
| Idle heap | 5.5 MB, 293 DOM nodes | 4.2 MB, 237 DOM nodes | none set |

Long thread (40 turns of 50 items is 2,000 items; 200 turns is 10,000 items):

| Measure | 2,000 items | 10,000 items | 7 Nov, 2,000 / 10,000 | Budget |
|---|---|---|---|---|
| Seed time | 36776 ms | 139307 ms | 38986 / 174971 ms | n/a |
| Open thread | 1029 ms | 986 ms | 2941 / 11681 ms | none set |
| Heap after open | 11.9 MB | 26.3 MB | 51.3 / 197.7 MB | none set |
| DOM nodes after open | 751 | 910 | 67920 / 338181 | none set |
| Scroll frame rate | 60.3 fps over 241 frames | 55.5 fps over 222 frames | 57 fps / 4.8 fps | 60 fps |
| Scroll p95 frame | 16.7 ms | 16.8 ms | 16.8 / 633.3 ms | 16.7 ms |
| Scroll worst frame | 16.8 ms | 66.7 ms | 83.4 / 633.3 ms | 16.7 ms |
| Scroll frames over 33 ms | 0 | 6 | 3 / 17 | 0 |
| Typing, input to next frame (median / p95 / max) | 9.2 / 18.9 / 18.9 ms | 9.4 / 19 / 19 ms | 16.1 / 18.5 / 19 and 18.3 / 20.7 / 21.7 ms | under 100 ms |
| Typing, slowest key event (p95) | 24 ms (24 ms) | 40 ms (24 ms) | 80 (32) / 528 (40) ms | INP under 200 ms |
| Thread switch to a short thread (3 runs) | 170-480 ms | 117-466 ms | 188-617 / 422-5696 ms | under 100 ms |
| Thread switch to the long thread (3 runs) | 189-214 ms | 139-319 ms | 600-1083 / 4854-11011 ms | under 100 ms |

The first switch to the short thread in each run is the slowest (480 and 466 ms); the
later two are 117-171 ms.

Side-panel tab switch, range of 3 runs (budget: under 100 ms). The harness now opens
Changes, Browser, Activity and Side chat from the "Open a tab" menu, so the Diff,
Files and Pull requests rows are not measured any more:

| Tab | 2,000 items | 10,000 items | 7 Nov, 2,000 / 10,000 |
|---|---|---|---|
| Changes (was Diff) | 95-110 ms | 79-85 ms | 102-130 / 446-580 ms |
| Browser | 108-110 ms | 77-145 ms | 113-117 / 571-1814 ms |
| Activity | 346-464 ms | 1023-1512 ms | 168-192 / 946-2409 ms |
| Side chat | 89-121 ms | 108-356 ms | 102-117 / 443-2577 ms |
| Files, Pull requests | not measured | not measured | 130-316 / 464-2267 and 115-125 / 537-2044 ms |

Against the budgets:

- Met: LCP, CLS, scroll at 2,000 items (60 fps, no frame over 33 ms, p95 at the
  frame budget; the 16.8 ms worst frame is one display tick over the 16.7 ms target, which the
  harness cannot tell apart from a vsync step, so it counts as met within that tolerance), typing input to next frame (9 ms median, 19 ms p95, both sizes) and
  the worst key event against INP 200 ms.
- Not met: scroll at 10,000 items (55.5 fps, 6 frames over 33 ms, worst 66.7 ms; the
  7 Nov figure was 4.8 fps); every thread switch (117-480 ms against 100 ms); the
  Activity tab (346-464 ms at 2,000 items, 1023-1512 ms at 10,000), and Changes,
  Browser and Side chat at 2,000 items are at or just over 100 ms (Changes 95-110,
  Browser 108-110, Side chat 89-121). At 10,000 items Changes and Browser mostly
  sit under 100 ms, with Browser at 145 ms in one run and Side chat at 356 ms.
- Not measured: web INP as the browser reports it for real clicks (the harness
  records Event Timing for typing only). The session-wide Event Timing worst was a
  `pointerout` of 744 ms (2,000 items) and 3240 ms (10,000 items), which lines up
  with the Activity tab switch; it is not a typing figure. Animation frame rates for
  the designed animations, terminal output and lists other than the thread list are
  not covered by this harness. "Nothing is slower than the baseline" holds for every row except the Activity tab at
  2,000 items (346-464 ms, was 168-192 ms), the idle heap (5.5 MB, was 4.2 MB) and the
  2,000-item typing p95 (18.9 ms, was 18.5 ms; inside the spread of a single run on a shared box).

The remaining misses on the 2 Dec run were thread and tab switching, the Activity tab and, once, the 10,000-item scroll (55.5 fps, 6 frames over 33 ms), which three later runs on main did not reproduce (below). The 10,000 item thread now opens in about 1 s with under 1,000 DOM nodes, where it was 11.7 s with 338,000.

Activity re-measured after `perf(web): mount the Activity tab's newest rows first` (2,000 items, 3 runs, box load 12-26): 142 ms, from 368-574 ms before the change on the same box; Changes, Browser and Side chat unchanged at 79-111 ms.

Thread switch re-measured after `perf(web): warm a thread's log on hover` (#2729, 2,000 items): the first switch to a long thread went from about 340 ms to about 120 ms in the harness.

10,000-item scroll re-measured on main after the virtualised list, before any further change (5 Dec 2026, three runs on the Linux box at load 9-19): 59.8, 60.0 and 60.3 fps with no frame over 33 ms. The 55.5 fps seen once in #2642 was a single run at load 12-17 and did not reproduce, so no regression was found. A CPU profile of the scroll showed the minimap costing about 50 ms per 4 s, growing with thread length; a fix is held until it can be measured.

The startup layout shift is the largest miss: CLS 0.51 against a budget of 0.1, from
the draft layout and `BODY`. At 10,000 items scrolling drops to under 5 fps, which is
the case the virtualised thread list in Phase 2 has to fix. Startup figures were not
measured in the 10,000-item run.

**Superseded in part.** The virtualised thread list (#321, `useRowWindow.ts`, `useHeldRows.ts`) and the startup layout-shift fix (d4fb9182a, the draft keeps its frame from first paint) have merged since this baseline, so the CLS and the 10,000-item scroll rows above are the numbers before them, not the current state. Re-measure before comparing.
