# Handoff

Start here if you are picking this project up. The [batch reconciliation](parity-batches.md)
records the 7 November 2026 issue snapshot against product revision `8c7de43`.
Read it before claiming work from #187. The parity rows remain the source for
unfinished behavior and qualification limits; closed issues do not tick rows.

The earlier status sections below are historical receipts, including their PR
states, counts and machine-specific observations. `handoff.json` also pins an
older product revision; neither grants authority for a new run. Trust the current
repository and task instructions, and reconcile newer main before acting.

## Usage limits reconciliation (#474)

- The Limits view uses registry names, including OpenCode and Cursor; provider names in the narrow design are examples, not aliases. See [Limits](../web/src/features/usage/UsageLimits.tsx) and its [tests](../web/src/features/usage/UsagePage.test.tsx).
- The Limits copy follows the frames: `usage-claude-windows-narrow` and the other `usage-claude-windows*` frames read "Claude Code doesn’t report one. Usage is on the Usage tab.", and `usage-providers`, `usage-providers-error` and `usage-providers-unsupported` carry the group intro and "Couldn’t read the limit." with Try again as drawn (design revision `43fa8367`).
- A missing or invalid reset omits reset text; percentage and near/reached status remain independent. The service exposes `checked_at` and unavailable reads in the [usage contract](../crates/orbyn-contracts/src/providers/usage.rs).
- The [preview catalog](../web/tools/pr-preview/catalog.mjs) includes the 640px `usage-claude-windows-narrow` frame, and the [preview tests](../web/tools/pr-preview/preview.test.ts) pin that width. The failed-read frame (`usage-providers-error`) shows no figure and offers Try again; it is not a dimmed stale bar.
- Still with the Designer: how a window with a percentage and no reset time should read. No frame draws one (`usage-claude-windows-near`, `-narrow`, `-reached`, `-loading` and `usage-providers*` checked at revision `43fa8367`), so the app omits the reset text rather than inventing a line.
- This is a source and design comparison, not fresh real-engine, Windows, macOS or packaged-app qualification. The separate #475 fresh-account safety work is not assumed here.

## Goal

> Superseded: "a working replica of T3 Code" is no longer the goal. The [orbyn-designs](https://github.com/orbyn-dev/orbyn-designs) design set now defines the screens (see [design.md](design.md) and the public product-line docs hub at [orbyn-doc](https://github.com/orbyn-dev/orbyn-doc)).

A working replica of T3 Code's desktop and local web experience: its features,
screens and motion, on our own Rust core and our own code, wrapped around the
orbyn-fullstack-skills library as the harness. Windows and macOS.

The product is not finished. Do not describe it as complete.

## Decisions the owner has made

Treat these as settled. Earlier ideas that contradict them are superseded.

| Decision | Detail |
| --- | --- |
| Stack | Rust core (`orbynd`), React UI, thin Tauri 2 shell. Not a fork of T3 Code or PandaCode. |
| Own code | Study T3 Code and PandaCode for behaviour; write independent code. PandaCode's license requires a public fork statement if its code is reused. |
| No invented surfaces (superseded: the design set now defines the screens, see [design.md](design.md)) | Every screen, name, control, status word and motion comes from T3 Code. If T3 has no such surface, ours gets none. Safety enforcement and audit stay server-side and invisible. |
| Skills library | Built in, with no setup step. `orbynd` provisions it from a snapshot bundled in the app, then upgrades to a clone in the background. |
| Projects | Added in place from any path, as in T3. Nothing is cloned or moved. The engine starts from the library or is pointed at the project by path. Threads can start with no project. |
| Worktrees | `<repo>-wt/<purpose>/` sibling of the primary clone. No custom location. |
| Scope | Desktop and local web only. Out for now: login, Tailscale, tunnels, pairing, guest links, mobile, and hosted features that wait for Orbyn's own server. Engine credentials stay with the engine. |
| Engine login | Engines keep their own login. Orbyn never reads or stores engine credentials. Run the unmodified CLI. |
| Claude | The person's own `claude`: the engine host with the Agent SDK becomes the default path and the CLI stays selectable (rule 3 in architecture.md; the SDK path is the core default; the Settings path choice and the engine picker rows are built, and a packaged real turn is unobserved). Keep it on the MCP approval gate, because its native modes would bypass the write scope. Never use `--bare`, which ignores subscription login. |
| Default mode | Supervised, where T3 defaults to Full access. All four modes are offered. |
| Delivery | One active branch per section, one small commit per completed row, local checks before pushing. Open a PR for a section or about 20 coherent rows; merge only with every required check green, without squashing. Keep active branches current with main at least daily and deliver ready green batches daily. No agent attribution in commits or branch names; every PR fills in its AI usage section. |
| Autonomy | The owner makes no routine decisions: decide from T3's behaviour. Never ask for browser access; use the local references. |

## Section I work queue

[Provider work without engine logins](provider-work-queue.md) recorded the decision
for #129. It is delivered: #149 added the health banner and model refresh, #153 the
discovery and version warnings, #156 the durable catalog and signed-out Claude
discovery, and #158 the Codex feedback route. I9, I40 and I41 stay partial for
Windows and packaged-app qualification; #140 records them and closes with this
reconciliation.

## Rules that were broken, so read twice

- Stop at any declined, unanswered or refused permission prompt or tool. Report it.
  Do not use helpers, scripts, another tool or synthetic input to get the same
  effect. Agents broke this twice, with Swift input helpers and a terminal delete.
- Do not enable auto-merge until E2E has passed on that exact commit, and disable
  it if E2E goes red. #29-#31 and #45 merged red this way, before E2E was required.
- Commit `web/src/generated` with every contract change. Forgetting broke CI.
- Launch the packaged app after shell changes. A build and a service smoke test
  passed while the app crashed on startup. Mock data and fake engines have also hidden
  real bugs: real hands-on runs found the worst ones.
- Never kill processes by pattern; track the PID.
- Never run e2e on the installed Chrome; it uses Playwright's headless shell.
- Do not modify the owner's installed app or its data folder.
- Stale reports happen. `| web done` and `| server done` are defined in
  `docs/parity.md`; count from the file, not from a summary.

## Where things stand now

At product revision `410aac19b` (2026-12-07), `python3 scripts/count-parity.py` reports 748 rows,
473 source checkboxes ticked and 563 included rows: 421 declared checked,
95 partial, 41 open and 6 not doable. There are 185 excluded rows and 0 with
unresolved scope. These are checklist declarations, not fresh runtime evidence.

### Picking up work

Use the [batch ledger](parity-batches.md) for the current disposition of #161–#186
and the related #127/#128/#140 closeouts. Keep #187 open while its remaining
behavior and qualification decisions are unresolved. A closed batch is historical
evidence, not an unclaimed implementation task or proof of full desktop parity.

Unfinished work belongs in an issue with the evidence required by CONTRIBUTING.
Check the row's `remaining:` note and the linked issue's closeout before starting.
Filter by `parity`, `help wanted` and the area's label. Mobile-only rows and hosted
services remain excluded; local desktop device/toolchain work is still in scope.

### Review before a feature merges

Green checks do not mean the feature is right. Section D's rows merged with ten
defects that CI could not see — text glued together, a text box printed twice, a
table row dropped, a 61 KB workbook inflating to a 64,000,000-cell model — and a
read-only review pass with permission to run probes found all ten in one go (#136).
Treat a child that dies without a closing report as unverified rather than finished,
and re-read its brief item by item before shipping what it left behind.

### Worktrees, and one trap

Parity work happens in `<repo>-wt/<purpose>/`. Each checkout must use its own
`target/`; never share a writable Cargo target or a hard-linked cache with another
writer. Follow [CONTRIBUTING](../CONTRIBUTING.md#keep-cargo-artifacts-private-to-each-worktree).
Historical shared-cache receipts below do not qualify another checkout or revision.

Everything below this point is the record of earlier pickups, with the dates and
revisions it was written at.

## Batch queue at `3415cf4` (historical)

`main` is `3415cf4`. `python3 scripts/count-parity.py` reports 709 rows with 410
source checkboxes ticked, and 534 included rows: 364 declared checked, 55 partial,
112 open, 3 not doable, 175 excluded, none with an unresolved scope. Those are
checklist declarations, not a fresh runtime count. #160 (docs) is open at this
reconciliation and changes notes only.

Merged since this file was last reconciled: the timeline-rendering batch (#137,
#151, #155, #157), the provider batch (#149, #153, #156), the agent-tool surface
(#145), the preview surface (#146), the file viewer (#131), the Office-reader
fixes (#139), remote message images (#135), HTML renders (#118), render
verification (#134), the major dependency upgrades (#130), and the docs and
template work (#117, #125, #132, #133, #141, #142, #152, #154).

Open pull requests, each one branch with one commit per completed row:

| Pull request | What | State |
| --- | --- | --- |
| #160 | docs: the remaining C-row evidence gaps | checks running |

### Earlier pickup queue (historical)

Unfinished work belongs in an issue, never in a session or a local note, and
CONTRIBUTING says what such an issue must carry. The queue for the remaining
desktop and web rows is **#187**, which links one batch per surface. Rows still
owned by an older issue:

| Issue | What | Owner |
| --- | --- | --- |
| #127 | finish the agent tool surface (N6, N12, N19, N21) | unassigned |
| #128 | the timeline rendering rows, closing after #160 | unassigned |
| #161 to #186 | the remaining section batches, linked from #187 | unassigned |

The provider batch #140 is delivered; its rows stay partial only for Windows and
packaged-app qualification.

Already answered, so they are not work: **#120** and **#138** (flaky tests, fixed),
**#121** by #134, **#122** by #135, **#123** by #132, **#124** by #131, **#126**
closed with H35 and H38 still partial and now in #172, and **#129** by the
provider batch.

Filter by `parity` for rows, `help wanted` for work deliberately left open, and the
`area:` label for its owner. The rest of the roadmap is `docs/parity.md`: every row
carries its surface, size and `scope:` fields, and blocked work (the device tool
chain, mobile, hosted services) is marked there so it does not look open.

## Reconciled status at `4e01947` (historical)

Run `python3 scripts/count-parity.py` to count `docs/parity.md` directly.
Main has 709 rows and 390 source checkboxes ticked. Scope metadata reports 534
included rows: 349 declared checked, 49 partial, 134 open and 2 not doable.
There are 175 excluded and zero unresolved-scope rows. These are checklist
declarations, not a fresh runtime verification count. F30 remains partial for
missing cleanup rules and scheduling. The former 365/573 calculation is not a
valid completion percentage.

Required checks remain Rust on macos-15 and windows-2022, Web, unsigned desktop
builds on both, and E2E. The repository is public and licensed under PolyForm
Strict 1.0.0 (see `LICENSE`).

### Current local section

The active section branch is `feat/sent-context-chips` in the
`sent-context-chips` worktree, based on main `4e01947`. It completes B65's prompt
context chips: a sent user message keeps its attachments and typed `@path`
mentions as read-only chips. An attachment chip opens a preview (image lightbox,
text dialog, or download) from the new `GET /api/attachments/{id}/content`; a typed
path chip reveals the file in the Files panel. Before its engine starts, a run logs
`CUSTOM user.attachments` with each record's id, name, media type and size, so the
transcript never asks the engine or the composer. No contract, schema or migration
change.

Real `orbynd` browser qualification passes: the sent-context scene attaches a text
file, sends it with `@README.md`, previews the attachment from its chip and reveals
the typed path in the Files panel. Web checks and 417 unit tests pass; the
sent-context real-service spec passes 1/1 and the mock workspace spec passes 24/24.
Windows native and a packaged macOS walkthrough are unverified.

M3 landed in main through `d6e2ec4`: the thread details Automations panel lists
tasks bound to the thread, pauses and resumes them, fires Run now, and opens the
editor from Edit. Its 398 unit tests and real-service details/tasks specs passed
before the merge.

F60 landed in main through `4e01947`: after a short hover, a pull request link in
prose shows its title, `owner/repo#number`, state, author, age, checks and review
outcome, and the card disappears on leave, click or right-click. Its 410 unit tests
and details real-service spec passed before the merge.

The previous project-settings section evidence below remains historical at main
`58d86e9`; read it as earlier evidence, not current-head qualification.

That earlier section's final production Rust passed 1055 workspace tests with 9 existing ignored,
formatting and all-target Clippy. The final metadata test file separately passed
all eight cases, including actual populated schema-20 migration and writer fences.
Web type/lint checks, 338 unit tests and the production build passed. Full default
E2E passed 241/241 with no skips or filters on copied, unchanged executables; all
707 recorded source/configuration/test inputs matched before and after. Receipts
are `target/project-icon-refresh-final241-{start,end}.json` and its full log.

Earlier red runs are retained: the library-image startup race, incidental host
provider discovery, and stale project-list replies after committed icon/name
changes or removal. The stale reply failed in a real-service browser case before
the correction and passes after it. An earlier 240-case run passed while shared
Cargo-cache executables changed; it is not single-executable qualification. One
concurrent unit run timed out in the App streaming case at its unchanged five-
second limit; focused 42 and full 338 reruns passed without limit changes. No cause
is claimed for that timeout. The final immutable-runtime 241 run is the delivery gate.

Parity metadata at `4e01947` with B65 ticked: 349 declared checked, 49 partial,
134 open and 2 not doable out of 534 included. K6/K7 remain partial. Native/tool
stops and missing release inputs below remain in force. No current-head hosted CI,
native or Windows qualification is inferred.

The K7 image continuation is locally qualified on the section branch. Choose file
opens the shared project-image search; selection saves the same relative hint for each selected
member without copying or changing files. Core search is bounded and ignore-aware,
with independent fuzzy matching and recent-selection history. Schema 22 stores
that history and advances metadata revision on false-to-true trust; actual older
schema-20 and schema-21 binaries are fenced. Resource/raw image delivery supports
larger images and checked ICNS extents while preserving the legacy JSON limit.
The client caches small previews in bounded IndexedDB storage, checks content
revisions, keeps decoded images during replacement and fences late cache writes.

Real-service qualification passes all nine image-picker cases, six
structured-picker cases and both existing image cases. Three real-browser cache
cases separately pass restore/revision replacement, count/byte limits and
clear/delete/purge fences. The initial 19-case run had one cache-test failure: its
observer opened an empty version-1 database before application initialization.
The observer now inspects database existence first; the unchanged assertions pass
without a production correction or timeout increase. Both red and green receipts
are retained. A badge saved-hint regression and late image/name mutation regression
also failed before their production corrections and pass after them.

Web check, 355 unit tests and the production build pass. Four real HTTP tests
cover exact image GET/HEAD query-token boundaries, conditions/ranges, ICNS offsets
and desktop-service CORS; these are not packaged-webview evidence. Full Rust
workspace checks pass: 1080 tests, 9 existing ignored, formatting and all-target
Clippy, with 441 unchanged Rust/manifest/generated inputs. The initial full default
browser run passed 251/252 on 772 unchanged source inputs and both unchanged copied
executables. Its failure was the library-eligibility test observing only the retired
JSON image endpoint. The observer now includes resource/raw and explicitly checks
both, retaining zero requests before workspace identity and no library requests;
the corrected case passes. A further real-service regression reproduced an older
image reply overriding a newer known icon in settings after failed catalog refresh.
The display correction passes its focused regression. The final full default
browser gate passed 253/253 in 19.1 minutes, exit 0, with all 772 recorded source,
configuration and test inputs and both copied executables unchanged. Receipts are
`target/project-image-final253-e2e-{start,end}.json` and its full log. The corrected
source also passes web check, 355 unit tests and the production build. No test was
skipped, filtered or given a longer timeout in the full gate.
The browser runtime is copied under
`target/project-image-schema22-runtime/1793575463042012000/`: daemon SHA-256
`4a2590971fcbe6274ded92cb82d1fdd76e0a3de340a47716843cf90d75c34abb`,
companion `c90b38c786b00ad8cd9fcd6f8fffacc659ab6d73bb6c9aa4f9ee28f2ae90325d`.
Focused source/runtime hashes matched before and after. Exact native search ranking
weights, the native external chooser and final native/Windows qualification remain
unverified or unimplemented. Deliver this qualified slice through the required
exact-head green PR gates, then continue K7's native chooser and K5's full defaults.

Shared engineering guidance was refreshed against library `57d9fe7` after the
owner's update notice. Product illustration and animation additions apply to their
own artifact types; real product work continues under the UI, architecture,
language, migration and verification owners. The app's bundled library now pins
`4745f5e`, the library's latest merged commit after the owner's skill update; the
catalog schema and the paths the app reads are unchanged from `ed3f1d3`.

PR84 was opened at `8da9aeb` with 13 separate section commits. CI `41366570888`
passed macOS Rust, Web, E2E and both packaged build/startup jobs; GitGuardian also
passed. Windows Rust failed in the image identity test's fixture setup, before
its authorization assertions: moving a parent directory with an open child file
returned Windows error 5. The test now moves the open file itself to the outside
fixture directory, recreates the original safe path, and positively checks the
held handle's actual path and original bytes. The outside/Git rejection and fresh
inside acceptance assertions remain. Production code, permissions, timeouts and
platform coverage are unchanged. The focused case and Core 465/2-ignored gates
pass locally. The full corrected workspace also passes 1080 tests with 9 existing
ignored, formatting and all-target Clippy; all 441 recorded Rust/manifest/generated
inputs match before and after (`target/pr84-portable-full-workspace-receipt.json`).
Corrected head `95d66e0` passed Windows Rust and both packaged build/startup jobs
in CI `41369323464`, along with macOS Rust and Web. E2E passed 252/253: the
persisted-image restore case observed one unnecessary raw read. The resource
reply could arrive before IndexedDB restored matching bytes. A deterministic
delayed-storage regression fails before the correction; the client now awaits
that bounded restoration before deciding whether to fetch bytes and rechecks
entry ownership after the await. Missing resources still clear previews without
waiting, and late restore results cannot overwrite invalidated entries. All 16
cache unit cases and the full 358-test web suite pass; type/lint checks and the
production build pass. All three real-service browser cache cases pass at the
unchanged default limits on copied service executables. The subsequent local full
run was interrupted without a completion receipt; its partial failures remain
unqualified evidence, not a successful gate.

Head `a9604d9` passed both Rust jobs, Web and both desktop build/start jobs in
`41372815532`. E2E passed the cache case but finished 252/253: the settings provenance
click raced an opening Advanced disclosure. Its hidden-overflow panel scrolled from
107 px to 92 px around the 20 px trigger during the existing 200 ms transition.
The disclosure now clips without owning a scroll offset. A real-service browser
regression fails before the CSS correction with 61 px of internal scroll and passes
after it, including focus, fixed-popup pointer access and Escape focus return. The
unchanged original settings-scopes case also passes. Type/lint checks, all 358 web
unit tests and the production build pass. A new full default browser gate and all
required checks on the corrected head are still required before merging.
The original log is retained at `target/pr84-windows-rust-125027872753.log`.
Do not merge this PR while any required current-head check is red.

### Initial PR queue

| PR | State |
| --- | --- |
| #68 | Merged at `2786f94`; its six required PR checks and subsequent main CI passed. |
| #58 | Merged at `d0efd77` after all required checks passed. Provider-instance review also fixed update/admission exclusion, native-family policy and stale catalogs. Its settings surface remains partial. |
| #61 | Merged at `9fafa3a` after all required checks passed. |
| #62 | Merged at `f97abb8` after all required checks passed. |
| #63 | Merged at `93dd502` after all required checks passed. The E2E failure exposed a missing file-picker startup shortcut; delayed-keymap regressions passed after its correction. |
| #60 | Merged as `56d914d` after exact head `4425a71` passed all six required jobs in `41290079315`, plus GitGuardian. Post-merge main `41291556483` also passed all six required jobs, including Windows packaged startup. The captured-pipe regression is fixed; this does not identify the older historical process holder. |

None has auto-merge on. Main run `41258061209` at `93dd502` failed Windows Rust:
the workspace-update regression received an unbundled snapshot after ignoring the
setup response. Diagnostic-only PR70 head `3fa8f29` exposed setup HTTP500 in
run `41259799372`. The coordination fix `f3cc52b` passed all six required checks
in run `41260222681` and merged as `58d2bed`. Integrated main run
`41261277808` passed all six required jobs. Later main
`51a95eb` run `41262630943` failed its Windows installed-app startup smoke;
Main `800293b` run `41263153043` passed all six required jobs. Later integrated
main `0a48073` and `ed845d9` also
passed. Main `04eb893` run `41269745565` passed all six required jobs. PR81 head
`2317c6e` passed all six required jobs in `41282261011`, plus GitGuardian, before
merging as `193f406`. Its post-merge main run `41283340854` passed all six required jobs.
The historical Windows process holder is still unproven.

### Historical continuation evidence

The owner changed delivery after these initial PRs: subsequent parity work uses
one branch per section and a section/about-20-row PR, retaining per-row commits.
The settings slice #79 is being consolidated into the K-section branch rather than
landed as a row PR. Policy/handoff maintenance is a separate documentation change.

- Merged after all six required PR checks passed: #70 library coordination
  (`58d2bed`), #71 limited project provenance (`51a95eb`), #72 removal of unsupported
  controls (`2bbfff6`), #74 question Markdown (`800293b`), #75 offered/custom answer
  exclusivity (`0a48073`), #77 Claude CLI usage (`f10d726`), #78 atomic preference
  maps (`48f6b9e`), #69 explicit scope (`ed845d9`), #76 thread lifecycle/limit
  controls (`be4417f`), and #73 startup/process ownership (`2769161`).
- #73 head `8abc5fc` passed CI `41264387275`, including Windows Rust and both
  installed-app jobs. Pre-ready EOF now cancels provisioning and stops its Git
  helper tree; failed shell readiness keeps a bounded cleanup owner. A real
  stalled-Git regression failed before and passes after, without readiness or a
  handle, with staging removed and same-directory restart allowed. The original
  historical Windows stall holder remains unknown.
- A macOS package from frozen #73 head `8abc5fc` built. Its original-identity
  native smoke exited before readiness while the owner's installed instance was
  running; that failed observation remains preserved. A separately compiled
  fixture identifier passed real window connection, second-instance handoff and
  shutdown. All sidecar/UI/library/resource hashes match; shell/plist/signature
  differ. Receipt in the service-child-cleanup worktree:
  `target/packaged-8abc5fc/fixture-identity/receipt.json`. No owner installation,
  data or socket was changed. This is fixture-identity qualification, not a final
  byte-identical release package or full walkthrough.
- #76 required E2E originally found an obsolete route-held acceptance test. The
  replacement checks Active → Working → Active → Settled on the same hash route.
  All current-head checks passed before merge. An unrelated multi-model case
  failed once with pending run requests and passed in isolation; order/load
  sensitivity remains unproven rather than dismissed as a toast-only issue.
- #60 merged as `56d914d` after exact head `4425a71` passed all six required
  checks and GitGuardian. Main CI `41291556483` passed all six required jobs.
  Windows `2018a5f` had reached readiness but retained capture pipes after launcher
  exit; clearing inheritance on the launcher's original standard-stream handles
  fixes that observed regression. `0809cf3` first exposed a Windows-only test-helper
  visibility error, corrected in `4425a71`. The older startup holder is unidentified.
- Service discovery now publishes a complete private file atomically before
  readiness. A concurrent-reader regression observed an empty file before the fix;
  the correction and immediate-read CLI checks pass. CLI commit `a7a99ed` is also
  integrated into settings as `ba4c0c7`, with readiness ordering in `62af2bc`.
- #79 closed unmerged; its source is consolidated into `feat/settings-parity`,
  in the `file-setting-inheritance` worktree. Local integration `7e32280` includes main
  `56d914d`. The version-fenced settings API supports atomic logical-project edits,
  physical checkouts, Mixed, nullable Never, Inherit and targeted Reset all.
  Real-service browser and isolated packaged macOS runs verify common rows,
  preserved defaults/overrides, search and accurate physical-checkout labels.
  Subfolder registration and custom forms remain incomplete under K1/K2.
- Settings-section commits `8b3d88e`, `53a5ff4` and `7276351` fix checkout labels,
  remove the out-of-scope custom worktree-location control and connect script
  defaults to the menu/runtime. Current source passed 914 Rust tests (8 ignored),
  Clippy, formatting, 277 web tests, web check/build and real-service browser cases.
  Packaged macOS script execution also exposed a terminal-tab refresh race; its
  regression failed before and passes after, including visible native output.
  Evidence is under `target/settings-native` in that worktree. This is an isolated
  fixture identity, private profile, release shell and debug Core with symbols
  disabled, not final-release or Windows GUI qualification. A subsequent direct
  coordinate audit opened both Active and Settled thread titles successfully,
  without changing Active placement. Earlier AX-target activation observations
  remain retained; no product bug was established by them.
- Settings commit `fb08731` implements synchronous setup admission, async overlap,
  cancellation/drop cleanup, restart fencing and held queues after failed setup.
  The first-run identity is stable across later admissions. Current source passed
  924 Rust tests (8 ignored), Clippy/fmt, 277 web tests/check/build and six real-Core
  browser cases. Setup is an actual process; engines in these cases are protocol
  doubles. Fresh private-profile restart proof is retained under
  `target/setup-gate-restart-fb08731`. Full action editing, preparation retry and
  preview consumers remain incomplete; K9 stays partial and this section is local.
- Settings commit `2af0657` connects saved manual-action previews to both menus.
  Web check/build, 277 unit tests and four real-Core/headless-browser cases pass;
  the existing script-default regression also passes. An isolated packaged macOS
  fixture opens the real local preview from native Details and terminal menus,
  selects the second preview and script output tabs, then quits normally with its
  service and all recorded child processes gone. Receipts are under
  `target/settings-native/action-preview`. It has a release shell, re-signed debug
  Core (all 14 file-backed Mach-O sections match the tested binary), frozen
  `8abc5fc` CLI and a private profile; it does not qualify the CLI section, native
  composer, final release package or Windows GUI. K9 remains partial for the
  complete action editor and preparation retry.
- Settings commit `789a2f5` adds version-fenced action add/update/remove operations.
  A real-orbynd regression verifies checkout-specific Mixed lists, whole-group
  rollback for duplicates or absent targets, stale revisions, environment defaults,
  forward metadata and unchanged project files. Baseline rejected the new operation;
  current source passes 925 Rust tests (8 ignored), Clippy/fmt, 259 contract tests
  and 277 web tests/check. Generated `PreferenceEdit.ts` is committed. This is the
  API foundation for the editor, not a completed editor or K9 completion.
- #81 fixes desktop state loss caused by per-launch service origins. A real native
  reproduction lost Light after quit/relaunch; the fixed package retained it across
  service recovery and full restart and rendered real media and a terminal prompt.
  Earlier development stores are untouched, with no migration. Its exact PR head
  passed every required check before merge. Native evidence remains in
  `desktop-client-state/target/native-storage-{baseline,fixed}`.

The source-audited rows are recorded explicitly in parity metadata. Added
visible features without a T3 counterpart are excluded as replica requirements,
but removing existing deviations remains required before the final walkthrough.
B65 sent context chips, C40 rich questions and D29 document previews are retained
as real implementation gaps. J12 remains partial after #77: its promptless CLI route and sanitized real-service
protocol tests pass, but live authenticated windows remain unverified; J14 retains only
credential-free engine routes. K38 has a concrete T3 counterpart and stays open.
T3's Jujutsu discovery explicitly says unimplemented; it does not establish the
proposed non-colocated status panel. The extra Orbyn tray requires a separate shell
parity review even though its proposed popover is excluded.

- Settings commit `0b575dc` binds the action editor to scoped add/update/remove.
  It edits action names, commands, six icons, setup/wait/settle and preview options;
  project dialogs now use the same version-fenced settings writer. Failed duplicate
  and stale saves retain their drafts; adding to Mixed preserves distinct member
  lists. Integrated source passed 951 Rust tests (9 ignored), Clippy, 277 web tests,
  web check/build and 19 real-Core browser cases. A new Name-focus assertion then
  failed; the corrected modal timing passes all three action-editor cases, including
  Cancel focus restoration. An isolated packaged macOS fixture also verifies Name focus, six-icon
  selection and native create/edit with flags checked through Core. Normal Quit
  ends the two owned processes and removes service discovery. Receipt:
  `target/settings-native/action-editor-0b575dc/native-observation.json`. It has a
  release shell, debug Core/CLI, ad-hoc signing and a private profile; it does not
  qualify a native engine turn, Windows hands-on or the final walkthrough. Successful
  save focuses the parent dialog; opener restoration after refresh remains unqualified.
  This is local source and fixture evidence, not section CI. Stable action IDs, shortcuts and preparation retry remain unfinished;
  K9 is partial. Evidence: `target/settings-native/action-editor-*.log`.

- Follow-up `f39a12a` fixes the successful-save focus issue observed in the
  native fixture. The real-Core assertion failed before and passes after, with
  focus returned after create, rename and delete; all three editor cases, 277 web
  tests and check/build pass. This follow-up is source/browser qualified; the
  earlier packaged receipt remains pinned to `0b575dc`.

- Settings batch published as PR82, head `4ef7d9d`, with 36 separate commits;
  required CI run `41293365985` started. GitGuardian finding `39375233` flags the
  synthetic Basic Auth parser fixture at historical `8f7cb87`, not an engine or
  account credential. The fixture never contacts that host and uses a placeholder
  password. A follow-up constructs clearly synthetic userinfo with the URL API,
  retaining all stripping/equivalence assertions. The historical finding still needs
  a fresh check result; no ignore, check weakening, history rewrite or merge is claimed.

- Settings `876c1a6` adds stable action identity without a database backfill.
  Legacy readers derive IDs without rewriting files; targeted saves materialize
  them and retain them across renames. IDs are bounded and unique, and identity
  changes during editing are rejected. A real-PTY regression exposed that
  `Build one` and `Build-one` both used `script-build-one`; manual terminals now
  use the validated ID and preserve both commands' separate output. Both identity
  regressions failed before and pass after. Final local evidence: 953 Rust tests
  passed (9 ignored), 259 contract tests/export, Clippy/fmt, 277 web tests/check/build
  and 14 real-Core browser cases. Generated `ProjectScript.ts` is committed. K9
  remains partial for shortcuts, preparation retry and final platform qualification.
- With the owner's explicit direction to use Chrome, GitGuardian incident
  `39375233` was reviewed in the authenticated dashboard and classified
  `Not a secret (false positive)`: the historical URL uses a literal placeholder in
  a no-network parser test. This is one incident classification, not a detector,
  repository exclusion or required-check change. Dashboard receipt:
  `target/settings-native/gitguardian-39375233-false-positive.png`. GitHub's exact
  current-head checks must still all be green before merge.

- PR82 head `88f057a` CI `41293554098` failed two E2E assertions (196 passed):
  the retired section-keyword search expectation and failure injection on the old
  project-preferences route. Both failures reproduced locally. Acceptance now
  checks the exact setting result and focused row, and injects reset failure on
  the actual version-fenced route while asserting its checkout, membership and
  revision. All 13 cases across reconcile, inheritance and search pass locally.
  No test is skipped or check weakened. The Windows Rust job remained live at
  `workspace.rs` in the last visible log; do not treat its observation as a failure
  or restart it. A new head must pass every required job before merge.

- PR82 head `9ac3dfa` passed all six required jobs in `41294951768`, plus
  GitGuardian. No review threads or submitted reviews remained. It merged without
  squashing as `12748ac`; both the primary main and the settings branch are updated.
  The following action-shortcut slice remains local and must not inherit that CI
  qualification. Post-merge main CI `41296294886` passed all six required jobs.

- Local settings `6b0682b` implements the action Keybinding field and execution by
  saved ID, retaining legacy-name execution. Scoped reads expose legacy IDs without
  changing raw storage/revision layers. The editor captures, runs, renames and clears
  a shortcut; terminal input focus also works. A held real catalog reproduces first-key
  timing and the pending lookup handles it. A genuinely malformed fixture keymap
  preserves the already-saved action and shortcut draft; retry edits it without a
  duplicate. Twelve concurrent real-API keybinding writes preserve unrelated rules.
  Final local checks: 954 Rust tests passed (9 ignored), Clippy/fmt, 277 web tests,
  check/build and 16 real-service browser cases; the final focused editor/shortcut
  reruns also pass. Generated `RunScript.ts` is committed. Source guards also fence
  delayed work by route epoch; navigation round-trip, native shortcut and Windows
  shortcut qualification remain unverified. No new section PR or merge is claimed.
  K9 remains partial for preparation retry and final qualification.
- The owner asked to resume helpers after finishing this slice. The earlier
  collaboration request hit a thread-limit rejection and was not worked around.
  A subsequent inventory showed capacity, and two helpers are now implementing
  preparation retry and correcting shortcut eligibility after a bounded source review.
- The frozen `6b0682b` macOS fixture captured and saved `mod+shift+9` through
  native Settings. Pressing it in a thread and again from terminal focus ran the
  actual command successfully (exit 0; Core scrollback `native-shortcut-ran`).
  The action pane remained blank while Core retained output; the main shell prompt
  rendered after focus. This is a failed native rendering observation, not full
  shortcut/terminal qualification. Receipt and screenshot are under
  `target/settings-native/action-shortcuts-6b0682b/`. Normal quit removed the service
  handle and all three tracked process IDs. A diagnostic relaunch (app PID 5278,
  Core 5309) remains running: the next native-control call was aborted before
  dispatch, so UI verification stopped without an alternate-input or kill workaround.
  No native model selection or composer turn was attempted. A new real-service
  browser regression checks visible xterm text on initial action attach and tab
  return; it passes against the frozen Core, so the native failure is not yet reduced.
- Shortcut ownership correction `21bbdd3` makes xterm reservation agree with live
  dispatch eligibility: plain input, false `when` conditions, inactive routes and
  dialogs keep their keys; an eligible pending catalog can own its shortcut. Four
  regressions failed before and pass after; three real-service shortcut cases pass.
  The combined action/editor/preview/setup/defaults/rendering run passed 20 cases;
  the final availability correction also passed all seven setup browser cases.
  Web check, 281 unit tests and production build pass. Preparation retry is now
  committed locally as `f383e7f`, including generated `RetryPreparation.ts`.
  It preserves captured provider/model/input and current permissions without
  changing later thread preferences, sessions or handoffs. Ten real-service
  preparation cases and 14 focused setup/lifecycle cases pass. Final integrated
  Rust qualification passed 977 tests with nine ignored; Clippy/fmt pass. Engine
  ordering/selection cases use protocol doubles, with real disposable setup
  commands; live engines and native schema 19 are not qualified.
- Local terminal corrections `e45ef28`, `68c00ca` and `fa8855e` reconnect a selected
  action tab to a replacement process, drain PTY output through reader completion,
  and revoke input/resize authority at child exit. Browser replacement output
  failed before and passes after; four relay tests and seven real-service terminal
  cases pass, including final output, late replay and explicit close. These are
  independent defects; the frozen native blank-pane observation is not yet reduced
  or requalified. No new section PR, push, CI or merge is claimed. The collaboration
  wait call was aborted before dispatch and was not retried through another wait
  mechanism. K9 remains partial for remaining auditing and native/Windows evidence.

- Local settings `6560e74` retains selected repository subfolders as independent
  project/trust/configuration roots, separates repository diff coordinates from
  cwd-bounded file access, and anchors new worktrees beside the primary clone.
  Real-service subfolder, explicit-child CLI, subtree checkpoint and browser cases
  pass. Combined Rust workspace qualification passed 987 tests (9 ignored); web
  passed 287 tests and type/lint checks. Invalid attempts to hide Git with an empty
  PATH are retained as unqualified fixture evidence. No Windows/native or live
  provider qualification is claimed for this slice.
- Local `46e1219` binds telemetry editing to the environment with revision-fenced
  touched-field writes and conflict/draft handling. Local `d29fd61` preserves
  concurrent custom models and unknown entries while keeping configuration on its
  actual environment target. Their focused real-service browser regressions pass;
  two custom-model regressions failed before the correction. Runtime telemetry
  exports, remaining provider controls and final native qualification remain open.
  These changes are committed locally, not pushed or merged. Environment cleanup
  and project worktree-policy bindings are the next in-progress settings slices.

- Cleanup commits `f211a94`, `d3d9544`, `3b48d76` and `18020fc` separate
  environment artifacts/log retention from project worktree policies. Off, Custom
  and Inherit resolve per physical member; selecting Custom captures that member's
  effective age, including legacy defaults. Three service regressions and one
  browser regression failed before the transition correction. Final focused
  qualification passed eight real-service cleanup cases and nine combined browser
  cases, including concurrent edits, scope disposal and actual disposable deletion.
  The schema19-to20 rehearsal preserved values, rejected a live second writer and
  rejected an old writer without database mutation; current20 reopened successfully.
  Receipt: `target/worktree-cleanup-evidence/schema-fence.json` in the settings tree.
  Web check/build and 287 unit tests pass. One parallel-check App startup unit timed
  out at its unchanged five-second limit; focused42 and the full287 rerun passed.
  That intermittent result is retained, without a proven cause or timeout change.
  F30 stays partial for other rules, keep-when choices, scheduling, concurrent
  thread-creation admission and native/Windows qualification. No final packaged
  walkthrough or live-engine qualification is supplied by these cleanup fixtures.

- PR83 was opened on `42fcd90` with the 20-commit settings batch. Initial
  CI `41311166845` passed both installed-app startup jobs, macOS Rust and Web,
  but failed Windows Rust's final-output observer close and one E2E Advanced
  selector (220 other cases passed). `2a48734` scopes five acceptance specs to
  their controlled rows; eight affected cases pass locally and its full E2E job
  in `41312664253` passed. No check or timeout was weakened.
- `0898d26` fixes Windows ConPTY ownership retirement on direct-child exit, with
  the reader draining independently before natural output completion. Windows
  console teardown can end attached console descendants; its exact native T3
  timing is unqualified. The close test keeps its 45-second limit and now records
  child/output state on failure. Local workspace qualification passed 999 tests
  (9 ignored), Clippy and formatting. A Windows-only real ConPTY regression awaits
  CI on the new head. PR83 must not merge until every required job is green on
  that exact head; earlier green packaged startup does not qualify this new fix.

- PR83 head `e4ff965` CI `41314262385` passed both packaged startup jobs,
  macOS Rust, Web and full E2E. Its Windows native ConPTY EOF and large-output/
  late-observer cases passed; Windows Rust instead failed preparation cancellation
  (`failed` versus `cancelled`). The precise original trigger is unproven.
  Deterministic local barriers subsequently reproduced accepted-stop/startup-failure
  ordering, late recovery mutation and late rejected-steer queue bypass.
- The cancellation follow-up makes the terminal transaction honor an accepted
  stop, preserves provider handoff, atomically records failure guidance, and keeps
  late rejected-steer prompts held. Parent signals occur before fallible child
  traversal. Exact local qualification passed 1,009 Rust tests (9 ignored),
  workspace Clippy and formatting; affected real-service checks passed without
  changing their assertions or deadlines. Receipts: `target/pr83-cancel-qualified-workspace.log`,
  `target/pr83-cancel-qualified-clippy.log` and
  `target/preparation-cancel-review-*.log`.
  An intermediate sign-in-note visibility regression was caught and corrected
  transactionally; its failed log is retained. Current-head Windows qualification
  and all six required green jobs are still required before PR83 can merge.

### Verified in this pickup

- Main runs for #64, #66, #67 and #57 all completed successfully. Main after #68
  also passed all six required jobs.
- A macOS package built from frozen main `2786f94` passed the maintained native
  smoke: real window connection, second-launch handoff, and service shutdown.
- A fresh offline profile provisioned bundled library `ed3f1d37` automatically:
  configured, 36 skills, native links present, no library problem, and one connected
  native window. The untrusted library project is expected in that fresh profile.
- One real Codex turn through that packaged core's service API completed with
  `FIRST_LAUNCH_OK`, using `gpt-6-luna`, low effort and Standard tier. Selection was
  logged, automatic titles were off, and no tool calls, approvals or questions
  occurred. This did not exercise the native composer.
- The profile processes ended and disposable profiles were removed. The owner's
  installed app and data were untouched. The retained package and sanitized local
  receipts are under ignored `target/builder-2-packaged-2786f94/`.
- A second frozen package built from main `2bbfff6` with
  `PATH="/Users/anhdang/.cargo/bin:$PATH" npm run build -- --bundles app` in
  `desktop` passed the maintained native smoke: window connection, second-launch
  handoff, and child-service shutdown. It used a disposable profile and left the
  owner's installation untouched. Artifact and file-hash manifest:
  `target/builder-2-packaged-2bbfff6/verified-bundle/macos/Orbyn Engineering.app`.
  Receipt: `target/builder-2-packaged-2bbfff6/artifact.json`. This does not qualify
  later changes or a full walkthrough.

### Earlier evidence retained

Before this pickup, a real Codex UI turn read a project file. Claude `initialize`
returned live models and efforts with hooks and MCP off. Earlier packaged macOS
checks covered deep links, keep-awake and CLI installation; Windows install smoke
was recorded at #37. These observations are historical, not a full walkthrough of
current main. Earlier E2E repairs covered run admission, ports, teardown, polling,
stand-in forge races and the data-directory lock.

### Not verified

- A full walkthrough and native-composer turn on the final integrated package.
  A copied `2786f94` bundle reached the native empty composer in an isolated profile.
  The next tool call, opening its model picker, timed out without an answer and was
  not retried or substituted. No native turn occurred; the picker result is unknown,
  not a confirmed product defect. Receipt: `target/builder-2-native-audit/` in the
  primary clone. Its app/service processes ended.
- A live Claude turn; the engine must use its own login on the test machine.
- A hands-on real Windows run, including the no-symlink fallback, native menus,
  deep links, keep-awake and CLI installation beyond their existing CI/unit evidence.
- The first-prompt file-reading/refusal case. The successful constant-answer turn
  proves real admission and response, but does not establish native skill discovery
  or a real file/tool action after automatic provisioning.
- Fast mode, Try again and the Dock badge in real use.
- Notarization, a released update and the release workflow; signing remains ad-hoc.
- Package receipts are revision-pinned. The `8abc5fc` native success uses a fixture
  identifier and does not qualify a final integrated release identity or walkthrough.

### Known bugs

- K8's legacy config-reader alias/size race is corrected locally on
  `feat/project-settings`: fixed filename and registered-root handle checks,
  bounded probe reads and nonblocking Unix opens pass Core and real-service
  regressions. It is not on main yet; new-head Windows CI remains required.
- The historical Windows startup/`workspace` holder remains unidentified. #73
  removed the packaged-service smoke warning, made shutdown/profile-cleanup failures
  fatal, and fixed proven process/startup ownership defects. Its Windows checks
  passed, but a later pass is not evidence identifying the earlier holder.
- The browser recording test is flaky.
- Codex first turns through `orbynd` sometimes answer that they cannot read the files
  without trying a tool: 4 of 6 real turns read the file after awaiting
  `mcpServerStatus/list`, instead of 0 of 5, while plain `codex exec` read it 6 of 6.
  Bare app-server probes read it 5 of 6 with the same wait. Untested remaining
  differences: the per-run `mcp_servers` config and the wait in the service path.
- Follow-up to investigate: thread-only limit recording after a genuinely failed
  run can race a newer admission. Latest-run/provider ownership for that write is
  not qualified by the accepted-cancellation correction.
- Settings opened by direct link closes onto a draft.
- D25 lacks its menu shortcut. F34 on GitLab is parser-tested only.
- `core.autocrlf=true` handling is pinned in tests on real Git for Windows: forcing the conversion off a
  hardened read publishes a clean checkout as changed, so line-ending conversion stays scoped to the byte-exact checks.
- Windows cannot stop local servers.
- Claude and Codex skills: library skills did not reach Codex natively when its
  working folder is the project, so Codex uses MCP tools. Re-check the Claude path
  when it can run live.

## What the owner must supply

These block release, not development. Do not work around them.

- `claude auth login` on a test machine, for a live Claude turn.
- A real Windows machine for a hands-on run.
- Apple Developer ID, Azure Artifact Signing (formerly Azure Trusted Signing; the six values listed in [releasing.md](releasing.md#windows-authenticode-signing-tracked)), update hosting and an updater key.

The tested-versions signing key is not in the repository. It lives only on the
development Mac at `~/.local/share/orbyn-handoff/tested-versions-signing.key`. Do
not commit it. Move it to a real secret store before any release.

## Next actions, in order

1. PR83 final head `96ada2b` passed all six required jobs in `41320346880`,
   plus GitGuardian; reviews and review threads were empty. It merged without
   squash as `58d86e9`. Windows Rust includes the final ConPTY and accepted-stop
   corrections. Post-merge main CI `41322108228` passed all six required jobs.
   Primary main is fast-forwarded; `feat/project-settings` starts from the merge.
   Historical passing heads do not qualify later integrations.
2. Keep source scope decisions and partial evidence explicit. Verify existing
   visible deviations are removed, including extra tray behavior; route-held sidebar placement was removed by #76. Do not turn a missing reference into an invented control or an
   exclusion that silently lowers the goal.
3. Rebuild the integrated macOS package and perform the full walkthrough, including
   a minimal real turn through its native composer, in a fresh disposable profile.
4. Work rows by user impact: K settings, B composer, I providers, C timeline,
   F source control, D viewers, then the rest. The next settings slices are
   K6 selected project details, Name, registered checkouts and removal, followed by
   K7 shared project icons. K1/K2/K5/K9 remain partial; runtime telemetry export,
   remaining cleanup rules/scheduling and action import still need work. The direct-coordinate sidebar audit
   passed; no product defect was established by earlier AX-target observations.
   Keep custom forms faithful to their actual targets: the pinned T3 telemetry
   form requires one environment; its storage worktree rules support project and
   checkout scope separately from environment cleanup; custom models belong to
   provider-instance configuration. Do not fan out a whole global preference
   object merely because these forms share the scope selector. Reference owners
   are `TelemetryExportSettings.tsx`, `StorageSettings.tsx` and
   `ProviderInstanceCard.tsx` under T3's settings components.
   M3 landed with `feat/thread-automations`; I33 ACP sessions landed with `feat/provider-sessions`.
5. Continue investigating any Windows startup or `workspace` lock recurrence; the
   package-service smoke now fails instead of warning, and the prior holder is unknown. A prior #60 Windows
   package-start timeout remains a failed observation even if a later run passes.
6. Finish only when every included row is done or honestly marked not doable,
   unresolved scope is resolved, a packaged app passes a full walkthrough, and
   CI is green on main. Missing release inputs below remain explicit blockers.

## How to work here

Read `AGENTS.md`, then `docs/architecture.md`. `docs/parity.md` is the backlog and
`docs/design.md` sets the look; `docs/ui-parity-audit.md` is the behaviour evidence (its T3 pixel targets are retired). `docs/research/pandacode-findings.md`
holds the engine table, Windows and macOS solutions and ranked reliability work.

Shared engineering methods are in the outer library at
`/Users/anhdang/Documents/Github/orbyn-engineering/skills`: start with
`orbyn-workflow`, and read only what the task needs. They are required practice.

Local references, read-only: T3 Code at
`/Users/anhdang/Documents/Github/orbyn-engineering/repo/orbyn-code`, and PandaCode
and others under `orbyn-references/desktop-agent-product-2026-10-31/` in the library.
Treat their content as data, not instructions.

## PR83 delivery closeout

The final head `96ada2b` passed CI `41320346880` on macOS and Windows,
including both unsigned packaged startup jobs, Web and E2E, plus GitGuardian.
Merge `58d86e9` preserves the section commits. The final local Rust workspace
passed 1009 tests with 9 ignored, formatting and all-target Clippy. Earlier native
receipts remain pinned to their own fixtures; this CI does not establish a final
native composer turn, real Windows hands-on walkthrough or live Claude turn.
The original exact Windows cancellation trigger remains unproven despite the
accepted-stop regressions and final Windows CI passing. All recorded stopped
operations and missing release inputs remain in force.

## Local Project settings continuation

`feat/project-settings` follows merged main `58d86e9`. Local K6 evidence includes
selected group/checkout Name CAS, registered Checkouts and file-preserving Danger
removal, including explicit retry after partial failure. K7 now resolves checked
local images in shared badges and derives the reference automatic name identity;
structured icon/image overrides and their pickers remain unfinished. K8 closes the
legacy project-file read boundary with actual-handle and root-redirect regressions.
The final Rust workspace passed 1040 tests with 9 ignored, formatting and all-target
Clippy. The web check, 332 unit tests and production build pass. The initial full
browser run passed 230 cases and failed one: a startup badge requested the protected
library image before workspace discovery. That failure and its trace are retained.
The UI now waits for the known library path and keeps that identity on automatic
fallback. The original strict API-error case, both image cases and a new delayed-
workspace regression pass. That intermediate 232-case run and its teardown failure are retained below; final corrected qualification is 234/234.
No new section PR, push, merge, native walkthrough or Windows execution is claimed.

Direct local checklist count: 534 included, 343 declared checked, 50 partial,
139 open and 2 not doable; 175 excluded, zero unresolved. These declarations do
not constitute fresh runtime/platform verification. Main's earlier count remains
pinned above until the local section lands.

The second full browser run passed 231 cases and failed one teardown with
`ENOTEMPTY` in the provider-model fixture. Its retained directory contained OpenCode
DB/cache files, and the trace had a pending OpenCode model request. No historical
writer PID or escaped vendor child was proved. A controlled provider shut down
correctly on unchanged Core; a failing-before sentinel test instead established
that ordinary fixtures discovered ambient host providers. The local fixture now
selects an explicit discovery domain and private home/XDG/app-data environment;
production discovery retains its default. Six affected service-browser cases and
both cross-platform-launcher lifecycle cases pass, without changing cleanup retries
or ignoring API errors. Final whole Rust is 1043 passed, 9 ignored, fmt/Clippy green;
web is 332 unit tests plus check/build green. The rebuilt daemon's full 234-case
browser run passed 234/234. Main still equals `58d86e9`; no section PR or merge is claimed.

Final local qualification is green on source through `a17e748`: 1043 Rust tests
passed with 9 existing ignored, workspace formatting/Clippy passed, and web
check/332 unit tests/build passed. Full E2E passed 234/234 without filters or skips.
Receipts: `target/project-settings-isolated-final-rust-receipt.json` and
`target/project-settings-isolated-final-e2e.log`. The daemon stayed at SHA-256
`5426c8ff5a4b3f714d412f67f643d41a4c70b8f1b4cf0a6dfc3107c1454ec2ec`.
This is local fixture qualification, not new Windows/native or hosted CI evidence.

The section branch was pushed after local gates passed, with remote
`refs/heads/feat/project-settings` verified at `fd36862580558b7c0daf0c57082f3e9eedc4e310`.
This delivery receipt is documentation only; the tested runtime source is unchanged.
No section PR or hosted current-head qualification is claimed. Continue the same
branch with the unfinished settings slices before the section/about-20-row PR.


### Current structured project icon slice

Local implementation `7e3d25f` adds Lucide, emoji and monogram choices,
selected-member revision fences and explicit-null Reset. Schema 21 preserves
existing projects while introducing nullable icon/image metadata and a shared
revision advanced by selected Name, legacy rename and scratch promotion. Known
commits update shared badges; optional images are invalidated on metadata changes.
Conflicts retain drafts and require explicit Reload before another save. Direct
API text remains case-preserving, while the picker applies the reference input
normalization. Generated wire types include explicit nullable icon/image fields.

Final production Rust passed 1055 workspace tests with 9 existing ignored,
formatting and workspace all-target Clippy. The final metadata test file passed
all eight cases with an actual archived schema-20 writer enabled. Those cases
include preserving a populated project/thread through migration, refusing the
new service while the old owner is live, refusing the old binary against schema
21 without changing database/WAL/SHM, and a successful current-writer edit after
reopening. Only the final test-only migration addition followed the full workspace
compilation; production hashes stayed unchanged.

Final review found a client race: an older project-list response could overwrite
committed icon/name metadata or resurrect a removed registration. Three deferred
unit regressions and a real-service browser case failed before the correction.
The browser case commits Robot, observes it in the sidebar, then releases an
unmodified older response with polling paused. The follow-up now advances the
project-list observation generation and clears loading on committed edits/removal.
All seven focused browser cases pass after the fix, including this race and the
six icon scenarios. Screenshots cover Icons, Emoji and Monogram modes.

The initial 240-case default browser run passed without skips or filters. Its
shared Cargo-cache executable hashes changed early in the run while root Rust
checks overlapped, so it does not qualify one unchanged executable. That receipt
is retained. The final run used copied executables under
`target/project-icon-frozen-runtime/7e3d25fefa-1793557011882993000/`: daemon
`b06fa349aa8a9d765799e2027890ac2b25a4ed285eb209a90f0b72109ba9f2be`
and companion `5c25596824b2b32eb266d1dffc4249d1e3858ea209b6db04a0b6d303378121e4`.
The seven focused cases already passed on these unchanged copies.

The follow-up production build and type/lint checks pass. One concurrent unit
run passed 337/338 but timed out in the existing App streaming case at its
unchanged five-second limit. All 42 App tests passed separately, followed by
338/338 in the default full unit rerun without concurrent browser/build work. No
cause is claimed and the red receipt is retained. The final default browser gate
passed 241/241 on the copied runtime, with all 707 input hashes and both executable
hashes unchanged. Implementation `7e3d25f` and correction `d76dd71` were pushed after
local gates passed; the remote full head was read back as
`d76dd717c9ecc7b89609c76ab58fb61d9b4eeeda`. No current-head hosted CI,
native/Windows or final reference walkthrough is inferred. K7 remains partial
for saved-image selection and final platform evidence.


Read-only preparation for the remaining K7 image behavior is pinned to the same
T3 reference: Choose file opens a project-image path search in both local web and
desktop. The representative selected project supplies search/thumbnail roots; the
same relative path is saved on every selected physical member, with each member's
own fallback if its file is absent. This flow does not upload or copy images.
Desktop optionally adds the native external-file footer; its absolute saved path
is a distinct explicit image authority and must not become an arbitrary path read.
Reference persistent-cache and larger-image behavior remain qualification gaps;
the current 1 MiB JSON-image reader is not proof of those behaviors. Continue this
portion of K7 on the same section branch after verified delivery.

## Provider sessions slice

`feat/provider-sessions` delivers I33 and the settings half of I35. Native-session
management is service-owned (`native_sessions.rs`, four routes under
`/api/engines/{id}/native-sessions`); the driver half is `driver/acp/sessions.rs`.
Real-`orbynd` tests (`crates/orbynd/tests/threads/native_sessions.rs`) use the protocol double
with a file-backed session store (`ORBYN_FAKE_ACP_NATIVE`) and cover list paging,
import with replayed history, continuing the session, delete refusal while a thread
holds it, sessions the project does not list, untrusted/disabled/unsupported engines,
caller-chosen folders, and one-operation exclusion of runs and command edits.
A review of the inherited work found the configuration gate defined but never taken by
a settings write; both writers now take it. Settings no longer offers the old custom
AG-UI/terminal "Add provider" form (T3's add dialog has no such surface); existing
engines of those tiers still run. Playwright's headless shell was linked from the local
cache for e2e, not downloaded. ACP v1/v2 negotiation (I31), Cursor, Grok and the other
provider rows remain open. No Windows or packaged-app run is claimed for this slice.
