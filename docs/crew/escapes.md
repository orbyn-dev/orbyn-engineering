# Crew escape flywheel: backend design

Design note for the escape backend (beta item 4k, U2). Status: PRs 1 to 4 are built, the web screens of PR 5 (5a-5c) are built, and
capacity-pressure retention (issue #686, built in #757, migration 58) is built, as the as-built sections below record.
Not built: the Review
queue item that would open `escape-report`'s mark dialog (`POST /api/crew/escapes/mark`), the Review-tab Escapes section (`entry-crew-review-escapes*`), and the scan calls from the merge and revert paths (note: the live Review tab `#/crew/review` now exists, and `#3011` wires `Propose a check` on reverted cards in `ReviewCard.tsx` to `AddCheckDialog` / `POST /api/crew/tasks/{id}/checks`). Retention
is capacity-driven, not age-based: nothing is pruned until a project's log is full. The screens are Crew Designs v79 on the real reads
(`escape-*`, [crew.md](../crew.md) "slice 4f, UI part C"); 25 of 28 frames are live and three are still drawn: one redrawn at v79 and
the two `escape-create-check*` at v20. All of them open by `#/preview/crew/<frame>`, which exists only in a build with the dev-only
previews flag. **Reached from the app (Crew Designs v87, behind `crew_preview`):** Settings › Crew has an Escapes row (button "Open", read out as "Open Escapes", no value
chip) that opens the live log at `#/settings/crew/escapes`; a row of the log opens that escape's page at `#/settings/crew/escapes/detail?id=`;
the log header carries a Coverage link to the coverage map for the same project (`entry-crew-coverage-link-log` and its narrow variants) and a
Settings link to the thresholds page (`escape-settings`, read only) at `#/settings/crew/escapes/settings`. Under the header a tab strip, "All escapes",
"Possible N" and "Report", sits on all three pages (the log, the possible list and the report page); "Possible N" opens the possible list (`escape-possible`)
at `#/settings/crew/escapes/possible` for the same project (`?repo=`) and "Report" opens the Dashboard report (`escape-dashboard`, titled "Escape report")
at `#/settings/crew/escapes/dashboard?repo=`, each selected on its own page (the report page draws "Possible" with no count and no header "Open the escape log" link, since All escapes replaces it); N is the log's own
Possible count (`GET /escapes`), an ellipsis read out as "reading" while it loads and a dash read out as "can't read" when it fails, never a 0 that was
not measured. With none waiting the list says "Nothing waits for you" (`entry-crew-possible-empty`) and draws no confirmed table. The coverage map
shows "Back to escapes" or "Back to Review capacity" at its top left only when its address says where it was opened from (`?from=escapes` or
`?from=capacity`, set by the two Coverage links); with no origin, or one it does not know, there is no control, and history is never read. The
escape thresholds page shows "Back to escapes" above its title (the log, `#/settings/crew/escapes`), and the log and the possible list show
"Back to Review" above the title in a 640 px window and in the 320 px panel (not at the full width, which keeps its crumb; Crew Designs v371).
"Back to Review" returns to Settings › Crew (`#/settings/crew`). The
Review-tab Escapes section (`entry-crew-review-escapes*`) is not built, and the log keeps its existing
"Dashboard › Escape log" crumb, which no beta page backs. Browser Back works. See "Propose a check" below for the act wired inside the detail page.

## What an escape is

A merge that got past review and checks and was later found defective. Four sources, from data the core already has. Every source
starts **possible**; **confirmed** only when a person confirms (the Settings frame counts a revert at once; the ruling overrides it):

| Source | Read from | Counts |
| --- | --- | --- |
| `revert` | `crew_merges.review_state = 'reverted'` (Crew's watch or the person's Revert) | **possible** at once, shown in the log and labelled so |
| `person_marked` | the person's "Mark as an escape" on a merge, or a review comment they promote | **possible**; the person's mark is the confirm, so it is confirmed at once |
| `post_merge_check` | `crew_merges.watch = 'broken'` on a merge that was **not** reverted (the forge watch sets this, `forge_watch.rs`) | only after a person confirms |
| `follow_up_fix` | a later commit on the target branch, see below | only after a person confirms |

A "reopened task" is not a source (`crew_tasks.state` has none); a person marks the merge instead.
## Possible-escape detection

Nothing here is confirmed until a person confirms; each signal fills the "Possible escape" card (`escape-possible`), one open candidate per merge.

1. **Revert of a merged crew task made outside the crew.** Reads `git log` of the target for a `Revert "..."` commit or `git revert`
   body naming a `merge_commit` we hold. False positives: a revert to bisect, or a re-land.
2. **Follow-up fix on the same files.** Reads the merge's file list (`before_commit..merge_commit`, from git; only `areas` is
   stored) and later commits within 14 days whose subject starts `fix` and that change an overlapping hunk.
   Highest false-positive risk of all: ordinary follow-up work, a typo, a rename. The card says why, as the design does.
3. **Post-merge check failure.** `watch = 'broken'` with `reverted_commit` null, from the forge watch's repository checks on
   the forge tip; the device's own checks only (forge CI status is Planned). False positives: a flaky check, a later merge's
   failure, a broken environment.

The scan runs after a merge, a revert and the watch's tick (at most 50 merges, 200 commits). It writes possible escapes only; a GET never writes; a dismissed commit is not offered again (unique merge, source, cause).

## Create a check

From a confirmed escape the person may ask Crew to propose a check. It is a **proposal**, never applied by itself:

- Crew suggests the gap: **test gap** (plain input and output) or **tooling gap** (a repo rule or tool step); the person can change it.
- **v1 only adds test files.** The brief is an ordinary crew task carrying the escape id, paths and what it asserts. It never
  edits `.orbyn/crew.json` or any policy file; the core refuses a diff that does. A tooling gap is logged with no proposal.
- **Proof before it is added** (the design's rule): it must fail on the escaped commit and pass on the revert or fix. If it
  passes on both, the row goes to `failed` and the person decides (`escape-check-invalid`).
- It merges through the **merge queue like any change**, with its own risk tier. **Authority is the lane rules' own:** the
  person confirms in the app (a `Person` route), workers hold no merge authority, N1 refuses the confirm path by name, lanes
  stay changeable only by `/review/{id}/remove-lane`, and Orbyn writes nothing into a repository itself (rule 4).

## Report

`GET /escapes/report` takes a project and 30, 60 or 90 days (default 60): merges, confirmed and possible escapes **counted separately** (reverted or not), gap
counts, checks added, being written and failed, and a per-week series, grouped by **engine and model**, **area**
(`risk::area_of`) and **lane**. A group under 10 merges returns `rate: null`, `low_sample: true`; a rate uses confirmed escapes only. An escape counts
against the engine, model and area copied from the merge **when logged**. A hard-deleted lead thread drops out, as for 4j.

**As built: the report.** `GET /api/crew/escapes/report?project=<id>&days=<30|60|90>` (core: `crew/escapes/report.rs`; wire types
`EscapeReport` and its parts in `crates/orbyn-contracts/src/crew_escapes.rs`, generated to `web/src/generated/EscapeReport.ts`). `days`
defaults to 60; any other value is `400 invalid_input`; an unknown project is refused (404), never served as an empty report. A read:
class **Local**, in `READS`, writes nothing, and **display only** (the Router and every gate ignore it). Answer, snake_case:

- `project`, `days`, `as_of` (Unix s), `min_merges` (the stored threshold the log and the counts use), `merges`, `possible`, `confirmed`,
  `dismissed` (never added together), `reverted` (escapes whose source is a revert, in any state: also counted in their own state).
- `gaps` `{test_gap, tooling_gap, unset}`: confirmed escapes by gap. `checks` `{added, being_written, failed}` over the window's escapes,
  from `crew_escape_checks.state`: `merged` is `added`; `proposed`, `writing` and `proven` (not yet merged) are `being_written`;
  `failed` is `failed`; `withdrawn` is in none.
- `weeks`: `[{week_start, merges, possible, confirmed}]`, every week the window touches, oldest first, empty weeks as zeros;
  `week_start` is the UTC Monday 00:00 in Unix s. A merge and its escape are counted in the week the merge reached the branch; a
  dismissed escape is in no weekly column.
- `by_engine`, `by_area`, `by_lane`: each `{rows, truncated}`, a row `{key, model (string or null), merges (number or null), possible,
  confirmed, dismissed, rate (number or null), low_sample}`. At most 16 rows (`ESCAPE_REPORT_ROWS_MAX`), busiest first (merges, then
  escapes, then key); `truncated` says when more groups existed, and the top-level `merges` counts every group.
- **Rate** = confirmed / merges as a fraction from 0 to 1; possible and dismissed are left out. `rate` is null and `low_sample` true
  when `merges < min_merges` (the doc's 10 is the default) or `merges` is null.
- **What merges record.** A merge row has an engine and areas, no model and no lane. So `by_engine` has one row per engine with its
  merges and rate, plus one row per (engine, model) for an escape that carries a model: `merges` null, `rate` null, `low_sample`
  true, `model` set. An escape with no model is in the engine row only. `by_area` counts a merge in each area it touched and an escape
  in each area copied onto it. `by_lane` rows are escape counts alone (`merges` null, no rate); an escape with no lane is keyed
  `unknown`. Escapes use the engine, model, area and lane copied onto them when they were logged.
- Merges use the counts read's query, so a hard-deleted lead thread drops out as for 4j. A damaged log is `500 unreadable`.

**As built: the Dashboard.** `escape-dashboard` reads the report in `web/src/features/crew/escape/live/LiveEscapeDashboard.tsx`
(figures in `DashboardParts.tsx`, the pure rules in `report-model.ts`), at `#/settings/crew/escapes/dashboard` (`?repo=`), behind the same
`crew_preview` flag as the log; it is reached from the "Report" tab of the log's tab strip, which the report page draws too, and its title row reads "Escape report". The window is the log's stored window (`report_days`) while that is 30, 60 or 90
(the report refuses any other, so the page marks no window, sends no read and offers 60), and the switch offers only those three; a press
reads again and drops the other window's figures. Rows are keyed by engine (a model row sits under its engine and shares its 16 rows), area
and lane, with Merges, Confirmed, Possible · dismissed and Rate; there is no project-wide rate. A rate shows on a row with merges and a
rate; a row with merges under `min_merges` says "Not enough merges yet", and a row with null merges (a model, a lane) says Not measured.
The low-sample banner is the page's own test (`merges < min_merges`). A cut list says "Showing the N busiest areas. More areas had
merges." (engines and lanes the same, with their own noun). A figure that was not read is a dash, never a zero. Tests: `live/dashboard.test.tsx`,
one per frame id.

**As built: the per-area counts.** `GET /escapes/counts?project=&area=` answers one area of that report (built with the escape log's
own window, `report_days`): the merges in the window that touched the area and the escapes logged against them, one row per engine,
possible, confirmed and dismissed never added together and **no rate**. `low_sample` is the log's own test (fewer merges in the area
than `min_merges`). An escape is counted in the area copied onto it when it was logged, a merge in its own `areas` value. Rows are
busiest first, so the list is useful cut: at most 16 rows (`ESCAPE_COUNT_ENGINES_MAX`), and `truncated` says when more engines had a
merge in the area. The area's `merges` total counts every engine's merges, cut list or not. An unknown project and an area that is not
a name (empty, over 300 characters, a control character) are refused, never answered as an empty list; an area the project never
merged into is an honest empty answer. Read only: it is in `READS` (class **Local**), and the Router reads no escape count in v1, so
nothing here decides an engine. The two route-counts frames are wired to it (see "As built: PR 5, web screens").

## Screens and the reads they need

All are `#/preview/crew/<frame>` in `web/src/features/crew/escape/`, reachable only in a build with the dev-only previews flag
(`__ORBYN_PREVIEWS__`); the log and an escape's page are also reached from Settings › Crew (see above), the other frames are not. Since PR 5 (see "As built: PR 5, web screens") every frame except the three drawn ones below reads the real
service. The table keeps the read each frame needs; `web/mock/` has no escape data. Frame ids: Crew Designs v20 in [orbyn-designs](https://github.com/orbyn-dev/orbyn-designs)
(path in `docs/match-kit.md`).

Still drawn on sample data, every button disabled: `escape-report`,
`escape-create-check` and `-tooling`. The dashboard is live on `/escapes/report` (see "As built: the Dashboard") and the two route-counts frames on `/escapes/counts`.

| Frame | Needs |
| --- | --- |
| `escape-log`, `-empty`, `-low-sample`, `-error` | `GET /escapes`: totals, per-engine counts, rows, `as_of`, `low_sample`; a read error is 500 `unreadable` |
| `escape-possible` | `GET /escapes/possible`, `POST .../confirm`, `.../dismiss` |
| `escape-create-check`, `-tooling`, `escape-report` | the Review queue's merge row, `POST /escapes/mark`, `POST .../check` |
| `escape-detail`, `-detail-tooling`, `-check-invalid` | `GET /escapes/{id}`: events, the check and its proof results, counts against, area record |
| `escape-narrow-window`, `-narrow-panel` | `GET /escapes`: the log in a 640 px window and the 320 px side panel |
| `escape-dashboard` (and its figures, low-sample, cut-list, model-lane, window, loading, refused, empty, error and narrow states) | `GET /escapes/report` by week, engine, area, lane (**built** and read) |
| `escape-route-counts`, `-route-shifted` | per-engine counts for the task's area (`GET /escapes/counts?project=&area=`, **built and wired**); display only: the Router does not read them in v1 |
| `escape-settings` | `GET /escapes/thresholds` (the stored config below); "ask each time" stays fixed in v1 |

## Data model

**One additive migration**, numbered when it merges. Migration numbers are contiguous and checked by tests, so the first
migration PR to merge takes the next free number and any other renumbers at its merge (rebase, bump, rerun).

- `crew_escapes(id PK, project_id, merge_task_id UNIQUE REFERENCES crew_merges(task_id), source, state, gap, gap_by, engine,
  model, areas, lane, reason, found_unix, decided_unix, decided_by)`. `state`: `possible`, `confirmed`, `dismissed`.
  `source` and `gap` are checked enums. `reason` is at most 200 characters, redacted by the same scrub the ledger uses.
- `crew_escape_events` (append-only outside migration 58's audited retention path; UPDATE always refused): `detected`, `confirmed`,
  `dismissed`, `reclassified`, `check_proposed`, `check_failed`, `check_proven`, `check_merged`, `check_withdrawn`;
  unique `(escape_id, kind, cause)`. The audit row is written in the same transaction as the state change (rule 6).
- `crew_escape_checks(escape_id PK, path, task_id, state, proof)`; `proof` is JSON: commit ids and two booleans.

**Stored:** ids, commit ids, paths, enums, areas, engine and model names, one short reason. **Never stored:** diffs, test bodies,
command output, prompts, secrets or comment text. On this device only (rule 4). Person and scan admission limits are 5,000 escapes and
20,000 events per project; capacity pressure clears oldest `dismissed`, then oldest `possible` rows, never confirmed or check-bearing history.
Core-owned check completion events remain durable even when a legacy/full log has no room; this is not a hard cap on all event writers.
Unreadable fails closed (rule 7).

## HTTP and route classes

All under `/api/crew`, Preview-gated; GETs in `crew::changes::READS`, writes in `STATE_CHANGING` with a `GUARDS` entry. Classes
follow [worker-token-isolation.md](../worker-token-isolation.md): `Person` routes are enforced (`routes/classes.rs`, `tests/routes.json`, `web/src/api/personKey.ts`).

| Route | Class |
| --- | --- |
| `GET /escapes`, `/escapes/{id}`, `/escapes/possible`, `/escapes/report`, `/escapes/counts`, `/escapes/thresholds` | Local |
| `PUT /escapes/thresholds` (the config) | Person |
| `POST /escapes/mark`, `/escapes/{id}/confirm`, `/dismiss`, `/gap` | Person |
| `POST /escapes/{id}/check` (propose), `/check/accept`, `/check/retry`, `/check/withdraw` | Person |

Confirm, dismiss and gap take a `seen` token (a mismatch is `409 stale`, as areas do). Mark accepts an optional `seen`: without it the mark itself is the explicit confirmation, including an existing possible escape. A supplied token is checked. Each answers with the escape as it now stands.
`check/accept` is the only route that starts a worker.

## PR plan

1. **Store and revert log.** Migration, tables, `revert` source (back-filled as possible), `GET /escapes`, `/{id}`, `/thresholds`.
   Tests: migration leaves older tables alone; a revert makes one possible escape, idempotent; immutable events; unreadable fails closed.
2. **Person acts.** `mark`, `confirm`, `dismiss`, `gap`, audit first. Tests: `409 stale`; refused without person transport;
   N1 refuses an agent; confirmed counts change only after confirm.
3. **Possible-escape scan.** Three signals, `GET /escapes/possible`. Tests: temporary git repos per signal and per false
   positive above; bounds; dismissed not re-offered; a GET writes nothing.
4. **Create a check.** Brief, proof, merge-queue path, `failed` state. Tests: passes-on-both refused; no lane removed; fake engine.
5. **Report and screens.** `/report`, `/counts`, web client, bindings, mock, the 17 frames on real data. Tests: week buckets,
   low-sample boundary, web tests per frame state. Counts into the 4j breaker or Router tie-break are **not** in this plan.
   Built in PR 5: `/counts` and `/report` (their own paragraphs under "Report", above) and 25 of 28 frames live on real reads (`web/src/features/crew/escape/live/screens.tsx`); only `escape-create-check`, `escape-create-check-tooling`, and `escape-report` remain drawn samples (`web/src/features/crew/escape/screens.ts`).

## As built: PR 1, store and revert log

Migration **51** (`store/crew_escapes.sql`), numbered when it opened; a later merge renumbers (rebase, bump, rerun). Read-only: no route writes (the person's writes are PR 2, below).

- **Tables.** `crew_escapes` as designed, less `crew_escape_checks` (PR 4). Table checks: `source`, `state`, `gap`, `gap_by`, `decided_by` are enums;
  `reason` is at most 200 characters; a possible row has no decision and a confirmed row is decided by `person`; one row per merge.
  `crew_escape_events` is append-only (UPDATE and DELETE refused by triggers, like `crew_area_events`), unique `(escape_id, kind, cause)`, no
  foreign key to its escape so the trail outlives a removed merge. `model` and `lane` are NULL until PR 2 and the scan record them.
- **The `revert` source** is written by the schema: the migration back-fills `crew_merges.review_state = 'reverted'` as **possible** (cause
  `revert:<commit>`), and a trigger on `crew_merges` does the same, in the revert's own transaction, for every later revert. Idempotent: the merge
  and the event are unique, so repeating a revert, or a dismissed escape, adds nothing. A merge whose lead thread is gone has no project and
  drops out, as for 4j. A failure to log never undoes a revert (`ON CONFLICT DO NOTHING`; any other refusal still errors).
- **Routes** (Preview-gated, class **Local**, in `READS`; writes are PR 2, as Person): `GET /api/crew/escapes?project=&state=&limit=&offset=`
  (counts for the report window by engine, possible, confirmed and dismissed apart, no rate, `low_sample`; one page of rows, newest found first),
  `GET /api/crew/escapes/{id}` (the escape and its latest 100 events, in ascending append order) and `GET /api/crew/escapes/thresholds`. A damaged log is `500 unreadable`.
- **Thresholds** are one JSON document in the existing `settings` table under `crew_escape_thresholds` (not a `pref:` key, so the account sync never
  carries it): `report_days` 60, `follow_up_days` 14, `min_merges` 10, `rate_multiple` 2; `stored` says whether a person's values are in force.
  Absent means defaults; present but unparsable, unknown-field or out of range is `unreadable`, never the defaults.
- **Retention.** Migration 58 adds the guarded clearing path below. `crew_merges.areas` is `CHECK(json_valid)`, so the revert trigger cannot see invalid JSON; valid JSON that is not a list of strings makes reads of that row `unreadable`.
- **Display only.** Nothing reads the log for a decision: the breaker, the Router and every gate ignore it (decision 2). Test-covered for the breaker.

## As built: PR 2, person acts

No migration. `store/crew_escape_person.rs` (the writes), `crew/escapes/person.rs` (core API), four routes in `routes/crew_escapes.rs`.

| Route | Does |
| --- | --- |
| `POST /api/crew/escapes/{id}/confirm` | `possible` to `confirmed`. The only way an escape becomes confirmed besides a mark. |
| `POST /api/crew/escapes/{id}/dismiss` | `possible` to `dismissed`. Not offered again. |
| `POST /api/crew/escapes/mark` | The merge becomes a confirmed escape at once (`person_marked`). A merge with a possible escape is confirmed (source stays); confirmed is returned as it is; dismissed is refused. |
| `POST /api/crew/escapes/{id}/gap` | Sets `test_gap` or `tooling_gap` (`gap_by` person) on a possible or confirmed escape. Not on a dismissed one. |

- **Bodies.** `project` (an escape or merge of another project is `404`), `seen` (the state and gap the person saw; a mismatch is `409 stale`),
  and for confirm, dismiss and mark an optional `note` (at most 200 characters, redacted, kept in the audit row; a mark's note is also the new
  escape's reason). Each answers with the escape as it now stands (`EscapeRow`). The existing read shapes are unchanged.
- **Transitions.** `possible` to `confirmed` or `dismissed`; both are final. The same act on an escape already in that state answers with it
  unchanged and writes nothing (a retry after a lost answer, whatever `seen` was). The opposite act is `400` in plain words ("This escape is already
  dismissed, so it cannot be confirmed now."), after the stale check. There is no undo in v1; a wrong decision is for the owner to rule on.
- **Audit first, one transaction** (rule 6): the ledger's audit row (`crew.escape.confirm`, `.dismiss`, `.mark`, `.gap`; who `user`, when, the
  note), then the state change, then the `crew_escape_events` row (`confirmed`, `dismissed`, `reclassified` for a gap; a mark writes `detected` then
  `confirmed`) whose `cause` is `person:<audit id>`. The state is read and compared inside the immediate transaction and the `UPDATE` repeats the
  old state, so two acts racing leave one decision. If admission would pass 5,000 escapes or 20,000 events, the same transaction first plans and audits eligible retention. If protected history leaves too little room, the act is refused without deleting anything.
- **Authority.** `Person` and enforced (`routes/classes.rs`, `tests/routes.json`, `web/src/api/personKey.ts`): browser mode and the CLI get
  `403 desktop_required`, a remote viewer `403 local_only`, the flag off `404`. All four are in `crew::changes::STATE_CHANGING`, so an agent's
  request is refused by path (N1); no MCP tool, CLI command, timer or scan calls them. Nothing confirms by itself: detection, the revert trigger
  and every later PR write `possible` only. A confirm feeds no breaker, Router or gate (decision 2); a test checks the area mode is unchanged.
- **Choices where the note is silent:** state and action names are the note's (`possible`, `confirmed`, `dismissed`; `mark`, `confirm`, `dismiss`,
  `gap`); `seen` is the escape's state and gap; the gap is built here because the PR plan lists it; confirmed and dismissed are final.

### The stable read API (for the backtest's `EscapeSource`, slice 4n)

On `Store` (`store/crew_escapes.rs`), over `EscapeRecord` and `EscapeEventRecord`; all read-only and all-or-nothing (`CoreError::Unreadable`):

| Function | Returns |
| --- | --- |
| `crew_escapes_of_project(project_id, merged_since)` | every escape of a project whose merge reached the branch at or after `merged_since` (Unix s), oldest merge first, more than 5,000 is `Unreadable` (narrow `merged_since`), never a shortened list |
| `crew_escape_of_merge(task_id)` | the escape of one merge, if any |
| `crew_escape(id)`, `crew_escape_events(id, limit)` | one escape; its trail, oldest first |
| `crew_escape_page(project, state, limit, offset)` | one page, newest found first, and the total |
| `crew_escape_tallies(project, merged_since)` | per engine: merges, possible, confirmed, dismissed |

`EscapeRecord` carries `merge_task_id` and `merged_unix`, never a PR number or a file list (diffs are not stored): an `EscapeSource` resolves the
PR from the merge's forge record and the files from git. **Count `state = confirmed` as an escape and keep `possible` apart** (decision 1); a rate
needs at least `min_merges` merges (`crew::escapes::escape_thresholds`). Field and enum names are stable; new columns are additive.

## As built: PR 3, possible-escape scan

No migration (the PR 1 tables already hold `post_merge_check` and `follow_up_fix`). `crew/escapes/scan.rs` (the scan), `crew/escapes/possible.rs` (the read),
`store/crew_escape_scan.rs` (candidates and the one writer), one route in `routes/crew_escapes.rs`, one contract (`EscapePossible`).

- **`GET /api/crew/escapes/possible?project=&limit=&offset=`** (Preview-gated, class **Local**, in `READS`): `{ project, as_of, total, rows }`, the project's `possible`
  escapes, newest found first, the same `EscapeRow` as the log (`line` and `reason` say why). A confirmed or dismissed escape is not listed. It reads only; it
  never runs the scan, so a GET writes nothing. The existing read shapes are unchanged.
- **Writes `possible` only.** The scan writes `state = 'possible'` with decided by nobody and one `detected` event (`decided_by` core, `cause` the evidence: `revert:<commit>`,
  `follow_up_fix:<commit>`, `post_merge_check:<merge commit>`). It cannot write `person_marked` or a confirm; the store refuses it. One escape per merge: the first signal
  that fires keeps the row, in the order 1, 3, 2 below. `model` and `lane` stay empty (the merge does not record them).
- **Signals** (the design's three):
  1. *Revert outside the crew.* A later commit on the merge's branch whose message names the merge commit and is a revert (`Revert ` subject or `This reverts commit <merge>`).
     Not offered when that revert was itself reverted or reapplied (a re-land) or its message says `bisect`. The crew's own revert already has its row from the schema.
  2. *Follow-up fix.* A later non-merge commit within `follow_up_days` (the stored threshold, 14) of the merge whose subject starts with the word `fix`, `fixes` or `fixed`
     (not `fixture`), not a revert, on a file the merge changed, and that changes a **line the merge added**: `git blame` at the fix's parent names a commit the merge brought in.
     A fix next to those lines (a pure insertion adds no old line), on other lines, on another file, called something else, or after the window is not offered. The reason says it may be ordinary follow-up work.
  3. *Post-merge check.* `watch = broken`, not reverted: the device's own repository checks only (forge CI status stays Planned). No git.
- **Candidates.** Merges of a project with **no escape row of any state**, made within the report window (60 days, stored), newest first. A dismissed escape therefore is never a
  candidate and the writer's `INSERT OR IGNORE` on the unique merge would keep it dismissed anyway; a repeat scan adds nothing.
- **Git, read-only.** Hardened git on the merge's own checkout (`merge-base --is-ancestor`, `log`, `diff`, `rev-list`, `blame`): no worker, no engine, no network, no repository write,
  no filter or diff converter. A missing repository, a merge no longer on its branch, or an unreadable object is **skipped** (counted, never guessed).
- **When it runs.** The doc says after a merge, a revert and the watch's tick. Those hooks sit in the merge code, which this PR does not touch, so the scan is a **bounded
  background step of its own**: `Core::run_crew_escape_scan`, started by the service (Preview only) once at start and then on every Crew watch interval
  (`ORBYN_CREW_WATCH_INTERVAL_SECS`; none when that is off). No route, tool or CLI command runs it. A later PR may also call `crew_escape_scan` from the merge and revert paths.
- **Bounds.** Per scan: 50 merges, 200 later commits per merge, 300 git calls, 60 seconds. Each git call is cut at the scan's deadline and its output is capped (1 MiB for the log, name lists and blame, 256 KiB for a diff). A capped `diff-tree`, `diff` or `blame` skips only that fix or file; a capped `log`, name list or `rev-list`, or an unreadable repository, skips the merge: it is counted as skipped, never half read. stdout and stderr are read together, so a chatty stderr cannot stall a call. The log is NUL-separated and every parsed commit id is checked against `rev-list <merge>..refs/heads/<branch>`, so a commit message cannot forge an entry; paths are literal pathspecs; the branch is read as `refs/heads/<branch>` (a tag of the same name cannot stand in).
  **Rotation.** A merge with no signal never gets a row, so the scan keeps a cursor (the merge time and id of the last merge passed over) in `settings` under `crew_escape_scan_cursor`, device config like the thresholds; a damaged value reads as none and is overwritten. The next scan resumes after it and wraps to the newest at the end, so every merge in the window is reached over successive scans. The cursor is written after the escape rows. A batch the writer refuses (it would pass 5,000 escapes or 20,000 events) is treated like a project that was full before git ran: counted as `refused`, passed over, and retried when the scan wraps. A merge that alone cannot be read inside the scan's time (or whose log is always over its cap) is counted as skipped and passed over, so no one merge pins the scan. A merge skipped this way is not scanned for its signals until it can be read.
  The scan asks the store whether a project can record before any git runs (`crew_escape_can_record`); a project that cannot is skipped with nothing written and counted `refused`. A batch that would pass 5,000 escapes or 20,000 events goes to the writer, which first plans retention (oldest dismissed, then oldest possible; confirmed escapes and escapes with a check are kept, see "Capacity pressure and writer migration (#686)") and refuses the batch whole, writing nothing, only when protected history leaves too little room. The log page says the same in its limit banner (`escape-limit`, #857).
- **Choices where the note is silent:** the order of signals when several fire, the bisect and re-land filters, blame (not a line-number overlap) as the meaning of "overlapping
  hunk", the 60-day candidate window, the own-tick runner instead of merge hooks, and `post_merge_check`'s cause being the merge commit.
- **Known limit.** The schema's revert trigger records a crew revert only for a merge with no escape row. If the scan already logged a `follow_up_fix` or `post_merge_check` for a merge, a later crew revert of it does not add a `revert` source or event to that escape (one escape per merge); the merge row still says `reverted`, and a person decides the escape as usual.
- **Not built.** A scan from the merge and revert paths; per-merge model and lane; any trigger from a route (a person's "scan now" is not in the route plan).

## Capacity pressure and writer migration (#686, #757)

Migration **58** preserves all existing rows and trails. A changed gap is refused before it would exceed the 100-event detail limit; a possible
escape stops gap changes at 99 events, reserving event 100 for confirm or dismiss. An identical gap on a non-dismissed escape remains an idempotent
retry, including at capacity. A dismissed escape refuses every gap write, including an identical gap. Existing oversized trails are retained and get no more gap changes. The reserved final visible slot applies to new trails that have not already exceeded the cap.
Detail reads retrieve the newest 101 events, use the extra event only to set `truncated`, and return the latest 100 in ascending append order, so a legacy trail's
latest confirmation or dismissal remains visible. No stored history is removed by a read. The existing oldest-first `crew_escape_events` reader remains
unchanged for initial detected-event provenance in check proof and backtest fix resolution. Check events are not subject to the gap-only cap.

`store/crew_escape_retention.rs` serves person actions, person check actions, scanner writes and the normal revert API. Under capacity pressure it
plans enough room before mutating, excluding the operation's current escape, confirmed escapes, any current check row, and every escape named by
permanent `crew_escape_check_tasks`. Eligible dismissed rows go before possible rows; each class is ordered by oldest found time, then id.
Other projects are untouched. Events without a surviving, classifiable owning escape, or with a mismatched project, are retained and unprunable.
A log containing only protected history refuses truthfully; there is no manual clear control or promise that the person can delete that history.

For each eviction, the same immediate transaction writes `crew.escape.retain` to the permanent audit ledger, records a compact immutable
`crew_escape_tombstones` row (merge task, project, evicted state/time and audit id), opens a validated deletion grant, removes the eligible events
and escape, and closes the grant. Normal event DELETE and all event UPDATE remain refused. A later failure rolls the whole operation back,
including evictions, grants and tombstones. Runtime code never drops or recreates a trigger. Parent-merge deletion may still remove an escape
through its existing foreign key, leaving its immutable orphan trail; retention does not guess that trail's state.

Tombstones suppress candidates, scanner writes and SQL revert detection permanently. A dismissed tombstone also refuses a person's mark.
A possible tombstone permits an explicit mark without `seen`, creating a new confirmed row; it still suppresses automatic detection. Tombstones,
check-task proof mappings and permanent audit receipts are never pruned: their compact storage can grow with historical merges.

Scanner preflight only reads a capacity plan, so an eligible full log still gets scanned. The writer validates still-existing project-owned merges and deduplicates
admissions before planning under the immediate writer transaction. Missing or foreign merges and a no-op revert of a non-merged task clear no history.
The writer re-evaluates current states; a concurrent confirmation cannot be deleted as possible. A direct SQL revert at capacity skips logging
and never undoes the revert. The normal API can clear eligible history first; only the typed unprunable-capacity outcome may skip logging, while
unreadable/store/audit errors propagate. Existing core-owned check finish/merge events retain their original durable semantics and can exceed the
admission limit; they are not silently dropped to manufacture a hard cap.

Current `Store` connections register escape writer protocol 57 before migrating. New triggers reject affected escape/event/check writes from an
already-open older connection that lacks that protocol function; older services also reject schema 58 on reopen through the existing schema-version
check. No deployed old process is assumed stopped by these source tests: normal Core startup still owns the data-directory lock. Migration is
forward-only and tested on a populated schema-56 database (the test applies migrations up to 56, then opens it with the current store, which applies 57 and 58). After an error, reopen with a compatible current service and retry; do not remove the
fence or restart an older writer against migrated data. Direct database tools must use the current writer protocol rather than bypass triggers.

## As built: PR 4, create a check

Migration **52** (`store/crew_escape_checks.sql`, the next free number when it opened; a later merge renumbers: rebase, bump, rerun). `crew_escape_checks(escape_id PK, project_id, path, asserts,
run, fix_commit, task_id, state, proof, note, attempts, diff_commit, diff_hash, diff_paths, approved_commit, approved_hash, proposed_unix, updated_unix)`: at most one check per escape. `crew_escape_check_tasks(task_id PK, escape_id, created_unix)` records **every task an accept ever created**, in the accept transaction, and is never deleted or cleared (a retry clears `task_id`, a new proposal after a withdraw replaces the check row). The
`check_*` event kinds were already in migration 51, so no kind is added. `store/crew_escape_checks.rs` (the writes), `crew/escapes/check.rs` (core API, the proof, the queue),
`check_brief.rs`, `check_paths.rs`, `check_proof.rs` (the scratch tree and the confined run), `host/confine` (`wrap_proof`: the proof's sandbox profile), five routes in `routes/crew_escapes.rs`.

| Route | Does |
| --- | --- |
| `POST /api/crew/escapes/{id}/check` | **Propose.** A confirmed escape with a test gap (or no gap yet) gets a proposal: one new test file `path`, what it `asserts`, the `run` command, and the commit it must pass on. Writes no task and starts nothing. |
| `POST /api/crew/escapes/{id}/check/accept` | **The only route that starts a worker.** `proposed` to `writing`, then the crew task. The proposal is read again inside the transaction (a changed path, assertion, command or fix commit is `409 stale`; an escape that became a tooling gap is `400`). A withdrawn check starts no worker. |
| `POST /api/crew/escapes/{id}/check/approve` | **A person approves the exact change the proof will run**, where this machine cannot confine the proof. Body: `project`, `seen`, `commit` (40 hex) and `diff_hash` (64 hex). |
| `POST /api/crew/escapes/{id}/check/retry` | `failed` back to `proposed` (a new round). Starts nothing: a person accepts again. |
| `POST /api/crew/escapes/{id}/check/withdraw` | `proposed`, `writing`, `failed` or `proven` to `withdrawn`. Cancels a worker still writing, stops a proof still running, turns down a queued merge of it. A writing check whose task is missing, ended or passed can be withdrawn. |

- **States.** `proposed`, `writing`, `proven`, `failed`, `withdrawn`, `merged`. `failed` covers a worker that stopped or was cancelled, a diff that was not exactly the one proposed test file, a proof
  that did not hold (including a check that passes on both), and a start that could not be made once a task existed. `withdrawn` and `merged` are final; a withdrawn check may be proposed again.
  A `writing` check whose change is read and recorded (`diff_commit` set) and not yet approved is **waiting for a person's approval**; no new state, so the migration's CHECK is unchanged.
- **Authority.** Person and enforced (`routes/classes.rs`, `tests/routes.json`, `web/src/api/personKey.ts`), in `crew::changes::STATE_CHANGING` with a `GUARDS` entry, local only, Crew
  Preview gated: browser mode and the CLI get `403 desktop_required`, a remote viewer `403 local_only`, the flag off `404`. No MCP tool, CLI command, scan or timer calls propose, accept,
  approve, retry or withdraw. Each takes `project` and `seen` (`{state, gap, check}`: the escape's state and gap and the check's state); a mismatch is `409 stale`, checked before git is read.
  Each answers `{escape, check}` (`EscapeCheckAnswer`). The same act on a check already in that state answers with it and writes nothing; the opposite act is `400` in plain words.
- **Audit first, one transaction** (rule 6): the ledger row (`crew.escape.check.propose`, `.accept`, `.approve`, `.retry`, `.withdraw`), then the state, then the event where the design lists a kind:
  `check_proposed` (a retry writes it again, cause `retry:<audit id>`), `check_withdrawn` (person), and from the core `check_failed`, `check_proven`, `check_merged` (cause `core:<task id>:<round>`, the round being how many `check_proposed` events the trail holds). Every cause is its own round's, and an event that meets the same escape, kind and cause is already recorded (`ON CONFLICT DO NOTHING`; any other refusal still errors), never an error to the person.
  Accept and approve have no event kind of their own (migration 51 fixed the list), so their record is the audit row (the approval's names the task, commit, hash and paths) and `attempts`. A start
  refused before any task exists writes `crew.escape.check.start_failed` and puts the check back to `proposed` with the reason, so one more accept retries it.
- **The brief** (`check_brief.rs`) is an ordinary crew task written on the lead's behalf and started through `launch_crew_task`, the entry `crew_start` and the review fixes use, so the router
  (refusals, the same-provider default of #675), the capacity gate, the secret and leak checks and the lease all apply. It carries the escape id, the one path (a write lease on exactly that
  file), what the test asserts, how it is run and the two commit ids, and tells the worker to commit. It carries no diff, test body or command output. The key (never sent) has one `file_scope`
  check on that path and protects `.orbyn/crew.json`. The worker is not given a lane, and no lane is removed or changed (`remove-lane` stays the only way).
- **Only one test file** (`check_paths.rs`). The design named no globs, so these are the rules. The path is relative, ASCII only (a non-ASCII name is refused, never normalised), at most 200 bytes, with no
  `..`, no hidden segment (nothing starting with `.`), no segment ending in a dot or a space, no Windows reserved name (`con`, `prn`, `aux`, `nul`, `com1`-`com9`, `lpt1`-`lpt9`, with or without an extension),
  no Windows 8.3 short name (`PROGRA~1`), and no backslash, glob character, colon, quote, `$` (which also refuses `CONIN$` and `CONOUT$`) or shell metacharacter. It is not a config, manifest or build file, **even inside a test folder** (lock files, `go.mod`, `CMakeLists.txt`, `pom.xml`, `Dockerfile`, `BUILD`,
  `WORKSPACE`, `rust-toolchain*`, `build.gradle*`, `tsconfig*.json`, the babel, jest, vitest, vite, cypress, playwright and karma configs, `vitest.workspace.*`, `docker-compose*`, `Gemfile`, `Rakefile`, `requirements*.txt`, `*.csproj` and the other .NET project files, `Directory.Build.props`, `global.json`, `deno.json`, `bunfig.toml`, `meson.build`, `BUCK`, `sitecustomize.py`, the CI folders and the manifests that define what a check does).
  **`conftest.py` is policy**: pytest runs it on collection, so it can run anything, and the check is refused. The path must be in a `tests`, `test`, `__tests__`, `spec`, `specs` or `e2e` folder or named
  `test_x`, `x.test.y`, `x.spec.y`, `x_test.y` or `x_spec.y`. When the task passes, the core reads the worker's committed change from git (`git diff --raw -z --no-renames --no-abbrev` against the commit the worker
  started from) and the change must be **exactly one added regular file, the proposed path**. A modified, deleted, renamed, link or submodule path, a second file or a different path makes the check `failed` and the
  proof never runs. There is no "few files" allowance: one file, so the approval below is easy to read. This is a second line after the key's `file_scope`.
- **The proof** runs the person's `run` command twice: on the escaped merge (`crew_merges.merge_commit`, which must be hex; it must fail) and on the fix (it must pass). The fix is the commit the body names, else the
  revert the merge recorded, else the commit the escape's detection named; an escape with none needs the person to name one. Only both together prove it. Passing on both is refused (`failed`, "passes on the
  escaped merge too"); failing on the fix too and the wrong way round are refused with their own words; a command that could not run (did not start, ran out of time, stopped) is `failed` with no verdict on the
  test. The proof stores two commit ids and two booleans, never output.
  - **Where it runs.** Each run is in a fresh scratch folder under the device's data folder (`crew-escape-proof/<id>`) with its own `tree` (made from `git archive` of that commit, so the person's `.git` (config,
    hooks, other branches) is not there, and any symlink or hard link in the commit is left out), `home` and `tmp`. The one test file is laid over the tree without following any link (each folder on the way is checked
    with `symlink_metadata`; a link or a file where a folder belongs is refused). The folder is removed after each run, and the tick removes any a crash left behind.
  - **What the command gets.** Its output and input are discarded. It has a time limit and stops at once when the check is withdrawn. Its whole process tree is reaped at the deadline, on a withdraw and on drop, a `setsid` child included (macOS and Linux: the descendants are read from the process table while the leader is unreaped, recorded with their start time, and killed on drop; Linux also makes the leader a subreaper, so a double-forked child is adopted back under it and the same read finds it; Windows: the job object). Limits (#704 stays open for the rest): on macOS a descendant already orphaned to `init` before any snapshot (a double fork whose middle process has exited), on both a leader that exits within the 100 ms between two records, a descendant forked after the last freeze round, and, for `terminate`, a child forked between the snapshot and the signal; closing those needs a container such as a cgroup or a launchd job. Where the process table cannot be read (`/proc` missing or refused, `libproc` refusing, another Unix) only the process group is killed. Only the proof records descendants while it runs, and `terminate` records those of the tree it is called on; a worker whose leader exits normally and is then dropped gets the group kill, as before. A terminal tab keeps the group-only kill. A credential folder too large to check for links makes the proof unconfined (a person approves it). It runs off the tick's critical path. Its environment is cleared and set to
    exactly `PATH`, `HOME` (the scratch `home`), `TMPDIR` (the scratch `tmp`), `LANG` and `CI=1` (plus what Windows needs to start a program): no token, key, session marker or account variable is inherited.
    The person's `run` command is arbitrary code the person wrote; apart from the restriction below it runs as the person.
  - **Confinement, or an approval.** Where the machine can confine it (macOS `sandbox-exec` in `host/confine/macos.rs`, or Linux Landlock ABI v4+ / `bwrap --unshare-net --unshare-pid` in `host/confine/linux.rs`, `#2971`) the proof runs under **the profile a Crew worker gets** (so every worker rule is inherited: the data
    folder denied, Claude's saved conversations and history denied, `(deny process-info* (target others))` on macOS or `--unshare-pid` on Linux so another program's command line and environment cannot be read, no task port, Apple events,
    LaunchServices or signals to others), and in addition: **no network**, **no launchd job** (`launchctl submit` on macOS), **no writing of any application's preferences** (`defaults write`, so another app's settings cannot be changed to start something outside the sandbox later), **no clipboard**, **no reading of the person's credential folders** (`~/.ssh`, `~/.aws`, `~/.gnupg`, `~/.config/gh`, `~/.netrc`, `~/.docker`, `~/.kube`, plus `Library/Keychains` on macOS and `.local/share/keyrings`, `.config/gcloud` on Linux; each denied by its path and by its real path when it is a link, such as a dotfiles `~/.ssh`, under `HOME` and under the account's own home, and at the target of a link inside it; the toolchain folders such as `~/.cargo` stay readable; with `HOME` unset or unresolvable the proof counts as not confined and waits for a person's approval), and **file writes only inside its own scratch folder and `/dev/null`** (the shared
    `/private/tmp` and `/private/var/folders` are not writable; the test has its own `TMPDIR`). The data-folder denial comes last, with the scratch folder opened again after it. It can still **read** what the person's account
    can read outside Orbyn's data folder, Claude's saved conversations and the credential folders above. **This is a mitigation, not a boundary:** it is the broad macOS sandbox (everything not named
    is allowed) or Linux `wrap_proof` confinement, so system services other than the ones named stay reachable on macOS, and the accept text says so. Such a run needs no approval. Anywhere else (Windows, an unsupported host, or a Mac/Linux host where confinement is
    unavailable) it would run with the person's own access, so **it never runs until a person approves the exact change**: the core records the commit and a SHA-256 over the sorted paths and bytes of the worker's
    change (`diff_commit`, `diff_hash`, `diff_paths`), the check stays `writing`, and the check view (`awaiting_approval`, `diff_paths`, the hash) shows the file and the hash. `check/approve` with that commit and hash
    writes the audit row first and lets the proof run. A different commit or hash is `409 stale`; a new change from the worker drops an earlier approval. The accept text says in plain words what runs, where, under what
    confinement, what it can write and read, and when an approval is needed. A non-test build ignores the test-only switch that says a world is not confinable.
  - **A flaky test can be proven by chance.** One run on each commit cannot tell a test that fails on the escape because of the bug from one that fails by luck or by the machine. Nothing
    enforces a human read of the test: with autopilot on, the only guard is that a check's task can be queued only once its check is `proven` (the guard below), and a proven check can still be a luckily passing one. The
    proof is evidence, not a verdict.
- **The merge queue.** A proven check is queued through `crew_merge_request` (the Review queue merge route's own entry), on the escaped merge's branch, so its own risk tier, holds, owed lanes and the person's
  required CI policy apply as for any change. The core queues only if the check is still `proven`, reads it again just before, and after the entry exists rejects it if the check was withdrawn meanwhile. When the
  queue refuses (no CI names set, no remote) the check stays `proven` with the reason and a person queues it from the Review queue. Nothing here merges, releases or authorises a merge.
- **The guard: no unproven check merges.** One shared helper, `Core::refuse_unproven_escape_check(task)` over the pure `escape_check_blocks_queue(task, recorded, check)`, refuses a task an accept ever created for a check
  (`crew_escape_check_tasks`) **unless the escape's current check names that same task and is `proven`**, with a plain reason, and **fails closed** (a record or check that cannot be read refuses). So a retried check
  (its task cleared), a withdrawn and proposed-again check (its row replaced), a failed or still-writing check, and an earlier attempt's task are all refused; only the current proven task passes. It is one line in each
  of the three entries into the merge queue, with no other change to queue code: `crew_queue_merge` (`autopilot/merge/queue.rs`, the lead's tool and the queue entry), `crew_merge_target` (`autopilot/merge/tool.rs`,
  which `crew_merge_request` calls, the Review queue's route) and `crew_queue_forge_merge` (`autopilot/merge/forge.rs`), and it is also part of `merge_blocker` (`holds.rs`), which both `crew_process_merges` and
  `process_forge_entry` call, so a task whose check stopped being proven after it was queued is blocked when processed. Paths checked for a bypass (by searching every non-test caller): the lead's MCP tool
  `crew_queue_merge` goes `crew_merge_target`, then `crew_queue_forge_merge`, then `crew_queue_merge`; the Review queue's `POST /crew/tasks/{id}/merge` calls `crew_merge_request`, which calls the same two; the escape check's
  own `escape_check_queue` calls `crew_merge_request`; and the only non-test caller of `add_merge_entry` is inside `crew_queue_merge`, after the guard. `process`, `watch` and `release` act on entries that exist and
  pass `merge_blocker`. Tests cover the lead tool, the forge entry, the Review queue route and the queue entry against writing, failed, withdrawn, retried and re-proposed checks (old task refused, current proven task
  accepted) and a damaged row or record.
- **Withdraw and a merge that is landing.** A withdraw is refused, with no state change and in plain words ("the merge is landing; withdraw after it ends"), when the check's queue entry is `merging` or its forge intent is
  `merge_requested` or `merged`; that read is inside the withdraw's transaction. The merge side re-reads the guard right after it writes `merging` (local queue) or saves `merge_requested` (forge) and undoes the step
  if the check is no longer proven, so exactly one order can happen and a withdrawn check never lands. A queue entry a crash left `merging` is settled at startup from git (docs/crew.md, "A local merge a crash interrupted"), so it
  does not hold the refusal for good; while a merge is live in the process the refusal stands. A withdraw that committed does not report an error for a queue entry that is already merged or out of the queue:
  the answer's `note` says so ("Already merged: the merge could not be stopped").
- **The tick** (`run_crew_escape_scan` calls `crew_escape_check_reconcile`, off its critical path, cancelled with the service): it records `merged` once the merge exists, finishes a `writing` check whose task ended
  while the core was down, **unwinds a `writing` check whose task never existed** (the process died between accept and the start) back to `proposed` with a plain reason, **turns down an open queue entry of any task
  whose check is no longer proven for it (withdrawn, failed, proposed again or gone)**, and removes scratch trees a crash left.
- **Read API.** `GET /escapes/{id}` gains an optional `check` (additive; absent for an escape with no check) with the diff, its hash and paths, and whether it awaits or has an approval. The other read shapes are unchanged.
- **Choices where the note is silent:** the proof command comes from the person (the repository has no test selector the core can trust); the test-file rules above; one file only; `conftest.py` is policy; at most one
  check per escape; a tooling gap is refused with no proposal and no row; only a confirmed escape can have a check; retry never starts a worker; approval is a state of `writing`, not a new state; confirmed escapes still
  feed no breaker or router.
- **Limits.** The proof lays one file over a commit, so a test that needs the worker's source changes to compile fails on both and is refused. The test environment's fake worker works in the project's own checkout, so the
  tests reset it between attempts; a real worker has its own worktree. Off macOS and Linux (Windows or unsupported/unconfinable hosts) there is no confinement: the approval is the control.

## As built: PR 5, web screens

Three web PRs (5a, 5b, 5c): no migration, no route, no read field and no new write. The web binds the reads and person acts
PR 1 to PR 4 already serve; 25 of the 28 frame ids in `web/src/features/crew/escape/names.ts` are live, and three stay drawn.

- **Live (real reads).** `escape-log`, `-empty`, `-low-sample` and `-error` (5a) and `escape-limit` (5b) on `GET /escapes`;
  `escape-possible` (5a) on `GET /escapes/possible`; `escape-detail`, `-detail-tooling`, `-confirmed`, `-dismissed` and
  `-gap` (5a), and the eight `escape-check-*` frames (5b), on `GET /escapes/{id}`. A check's propose, accept, approve, retry and
  withdraw send the person's own check routes, and its retry, withdraw and approve are that page with its dialog opened by a
  click. **Propose a check** (`live/propose.tsx`) is the design's `escape-create-check` dialog on the real `POST /escapes/{id}/check`:
  the button on a confirmed escape with no check (or whose check was withdrawn, and whose gap is not a tooling gap) opens a dialog
  on `web/src/ui/Dialog.tsx` with the escape's name, merge, what it counts against and its gap (read only), and the person's own
  new test file, what it asserts, how it runs and an optional commit it must pass on (left out of the body when empty, so the
  service uses the revert or fix it recorded). Nothing is sent before "Propose the check"; the body carries `project` and `seen`
  (the escape's state and gap and the check's state); the dialog is busy while the write is in flight, one press sends one write,
  and a refusal (`stale`, a path the rules refuse, a tooling gap) shows the service's own words with what was typed kept. A proposal only
  writes a row: accepting stays the only act that starts a worker. The path rules are the service's, so the form checks none.
  The Planned pill on the button is gone; the model row and the tooling-gap proposal keep theirs. `escape-settings` (5c) reads `GET /escapes/thresholds` (read only); `escape-narrow-window` and `-narrow-panel`
  (5c) are the same log read in the design's 640 px window and its 320 px side panel.
- **Still drawn samples, three.** `escape-report` (`POST /api/crew/escapes/mark` has no Review-queue trigger yet,
  and its how-found and fix fields are Planned; note `#3011` wires `Propose a check` on reverted cards in the live Review tab to `AddCheckDialog`) and `escape-create-check*` (the
  v20 sample with the Review queue behind it; its dialog is built on the escape's own page, see Propose a check above).
  `escape-report` is drawn at v79 with Planned pills, and `escape-create-check*` stays at v20.
- **Route counts, live.** `escape-route-counts` and `-route-shifted` (`live/LiveRouteCounts.tsx`) read `GET /escapes/counts?project=&area=`
  for one area: one row per engine with its merges and its possible, confirmed and dismissed counts apart (never added), " · low sample"
  under the threshold, and "Rate: Not measured" because the read carries no rate. A cut list says so; a failed read says "Can’t read the escape counts"
  with a retry, never a zero; an area with no merge says so. Display only: the Router does not read these counts in v1, and the card says so.
  No screen of the app has a task's chosen engine or area to show yet, so the chosen engine and the task beside the counts stay the design's
  sample (labelled as such), and the area comes from `?area=` in the hash (the frame's own sample area when absent) and the project from the
  project chip. Nothing is read while Crew Preview is off.
- **Where it lives.** `web/src/features/crew/escape/live/screens.tsx` maps each live frame to its read, and
  `LiveEscapeLog.tsx`, `LiveEscapePossible.tsx`, `LiveEscapeDetail.tsx`, `live/check.tsx`, `LiveEscapeSettings.tsx`,
  `LiveRouteCounts.tsx` and `LiveEscapeDashboard.tsx` draw them over `live/api.ts` and `live/useEscapes.ts`; `screens.ts` splits live from drawn and `names.ts` lists every
  frame. The drawn frames are `report.tsx`, `create-check.tsx`
  and `create-check-tooling.tsx`. Tests: `live/*.test.tsx`, `frames.test.ts` and `web/e2e/crew-designs.spec.ts`.
- **Writes stay a person's.** Every act is a person's click carrying `seen`; a stale answer shows the service's own words and
  reloads, and drawing a screen never writes. Settings save stays Planned (the thresholds read is bound; no write).
- **Derived, not invented.** The log's limit banner draws only when the unfiltered read's total reaches the store's own 5,000 cap
  (`ESCAPES_PER_PROJECT_MAX`, `store/crew_escapes.rs`). It follows retention (#757), not a refusal: "This project holds 5,000 escapes,
  the limit. To make room for a new escape, the oldest dismissed escapes, then the oldest possible ones, are removed. Confirmed
  escapes and escapes with a check are kept. If every escape is kept, a new one is refused. How many are kept now: Not measured."
  The log read carries the total but no kept count and no retention result, so that figure reads Not measured with a Planned pill.
  The 20,000-event limit is not on the read, so the banner does not name it. The log's heading names the count the read returns; the narrow panel
  draws the frame's first four cards, the narrow window the page's rows.
- **Not built.** A merged escape's "Merged to main" timeline row and the escape page's as-of line (the detail read carries no `as_of`, while the log read does and its page shows it, and no read carries the merge row); `escape-report` (`POST /api/crew/escapes/mark`) from a Review queue item (the live Review tab now exists, and `#3011` wires reverted cards' `Propose a check` to `AddCheckDialog` / `POST /api/crew/tasks/{id}/checks`, while mark-from-Review remains unbuilt). (`/api/crew/escapes/report` and `/api/crew/escapes/counts` are built and wired to `LiveEscapeDashboard` and `LiveRouteCounts`, see above.)

## Decisions (owner)

1. A revert is a possible escape at once, labelled so; confirmed only by a person. Counts are shown separately.
2. v1: confirmed escapes do not feed the 4j breaker or Router tie-break (display and checks only); revisit after real runs.
3. v1: post-merge failure is the device repository's own checks only. Forge CI status is Planned.
4. v1: a created check only adds test files, never policy files. Constants (60 d, 14 d, 10 merges, 2x) are defaults stored as
   device config (existing scoped settings, no new table).
