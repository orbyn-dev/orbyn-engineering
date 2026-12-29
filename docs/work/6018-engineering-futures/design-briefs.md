# Design briefs — Autonomous maintenance and five engineering futures

[Parent tracker #6018](https://github.com/orbyn-dev/orbyn-engineering/issues/6018) · [Design gate #6037](https://github.com/orbyn-dev/orbyn-engineering/issues/6037) · [Execution plan](./plan.md)

Build-ready `orbyn-designs` specifications for all missing UI frames across `#6038` and `#6019`–`#6023`. Every capability embeds into an existing Crew surface (`crew-designs.html` or `counterexamples-designs.html`). **Zero standalone dashboards, zero new top-level tabs.**

## Shared conventions and tokens

Design source: `orbyn-designs/artifacts/crew-designs.html` (Pass 644 shell) and `orbyn-designs/artifacts/counterexamples-designs.html` (`v1`, `cx-*` cards). Runtime implementation maps these variables into `web/src/styles/tokens.css` (`docs/design.md`), keeping literal colors confined to `tokens.css` and `orbyn-designs` artifacts.

| Role | `orbyn-designs` (`[data-th]`) | Light | Dark | Dim | `web/` semantic token |
| --- | --- | --- | --- | --- | --- |
| Sheet / main | `--main` | `#ffffff` | `#0a0a0a` | `#161616` | `--color-surface` |
| Sidebar / sunken | `--side` | `#f9f9fa` | `#000000` | `#101010` | `--color-sunken` |
| Primary ink | `--ink` | `rgba(0,0,0,0.90)` | `rgba(255,255,255,0.94)` | `rgba(255,255,255,0.92)` | `--color-text` |
| Secondary ink | `--sub` | `rgba(0,0,0,0.68)` | `rgba(255,255,255,0.72)` | `rgba(255,255,255,0.76)` | `--color-textSoft` / `--color-muted` |
| Hairline / border | `--line` / `--border` | `rgba(0,0,0,0.065)` / `0.08` | `rgba(255,255,255,0.075)` / `0.10` | `rgba(255,255,255,0.08)` / `0.11` | `--color-border` / `--color-borderStrong` |
| Selection / raise | `--sel` / `--raise` | `rgba(0,0,0,0.06)` / `0.032` | `rgba(255,255,255,0.085)` / `0.05` | `rgba(255,255,255,0.09)` / `0.05` | `--color-rowHover` |
| Action needed (Amber) | `--wait`, `--cx-waiting-*` | `#b45309` | `#fbbf24` | `#fcd34d` | `--color-warnText`, `--color-warnSoft`, `--color-warnBorder` |
| Failure / removal (Red) | `--bad`, `--cx-failed-*`, `--removal` | `#c22020` | `#f87171` | `#fca5a5` | `--color-danger`, `--color-dangerSoft`, `--color-diffDel*` |
| Working / active (Blue) | `--blue`, `--cx-working-*` | `#1d4ed8` | `#60a5fa` | `#93c5fd` | `--color-info` / `--color-primary` |
| Verified / addition | `--good`, `--cx-done-*`, `--addition` | `#046c4e` | `#34d399` | `#6ee7b7` | `--color-success*`, `--color-diffAdd*` |
| Primary button | `--button` / `--button-ink` | `#111111` / `#ffffff` | `#ffffff` / `#000000` | `#f2f2f2` / `#101010` | `--color-primary` |

Shared layout and responsive rules:
- Desktop shell matches `.app` (`--reading: 760px`, `--sidebar: 260px`); narrow frames match `.app.narrow` (`390px` for `cx-*` / Thread / Decisions; `420px` for `CrewSettingsPage`), with zero horizontal scroll (`overflow-wrap: anywhere`, stacked panes at `@container (max-width: 520px)`).
- Every `orbyn-designs` frame must be authored and reviewed across Light (`data-th="light"`), Dark (`data-th="dark"`), and Dim (`data-th="dim"`) before any `web/` visual PR lands.
- Focus rings always use `:focus-visible { outline: 2px solid var(--color-focus); outline-offset: 2px }` (`#4285ef` in design previews). Never rely on color or motion alone; pair every state with a text pill and sentence.

### Surface index

| # | Capability & issue | Existing Crew host surface | New `orbyn-designs` frames |
| --- | --- | --- | --- |
| 1 | Autonomous Maintenance (`#6038`) | Project Settings (`CrewSettingsPage`), Return Briefing (`ReturnBriefingCard`), Needs You (`NeedsYou`) | `crew-settings-maintenance-policy`, `crew-settings-maintenance-narrow`, `crew-return-briefing-maintenance`, `inbox-maintenance-escalations`, `crew-maintenance-paused-uncertain` |
| 2 | Bug Immunity (`#6019`) | Counterexamples (`cx-*`, `InlineFindingCard` / `ComparisonCard` dialog) | `cx-immunity-rules`, `cx-immunity-transfer-diff`, `cx-immunity-ledger`, `cx-immunity-narrow` |
| 3 | Future State Simulator (`#6020`) | Futures (`crew-futures-*`, `FuturesDialog` / `Report`) | `crew-futures-upgrade-timeline`, `crew-futures-upgrade-refusal`, `crew-futures-upgrade-stale`, `crew-futures-upgrade-narrow` |
| 4 | Architectural Intent Debugger (`#6021`) | Living Engineering Memory (`ProjectDecisions` detail drawer / `crew-futures-history`) | `crew-decisions-intent-debugger`, `crew-decisions-intent-unknown`, `crew-decisions-intent-narrow` |
| 5 | Autonomous Complexity Reduction (`#6022`) | Reality Comparison (`crew-reality-compare`, `RealityCompareCard`) | `crew-reality-complexity-delta`, `crew-reality-complexity-rejected`, `crew-reality-complexity-narrow` |
| 6 | Engineering Time Machine (`#6023`) | Project Workspace / Regression Investigation (`WorkspacesCard` / `ActivityRecords`) | `crew-workspace-time-machine`, `crew-workspace-time-machine-conflict`, `crew-workspace-time-machine-narrow` |

---

## Surface 1 — Autonomous Engineering Maintenance Policy & Status (`#6038`)

### Crew IA placement and contracts

1. **Project Settings drawer / section** inside `CrewSettingsPage` (`web/src/features/crew/settings/CrewSettingsPage.tsx`, extending `crew-settings-execution-finite` and `crew-always-on`):
   - **Mode segmented radio group:** `Off` (default for existing projects) | `Observe` (read-only/sandboxed discovery, zero edits) | `Autonomous` (reproduce + isolated repair + independent verifier) | `Continuous` (Autonomous + scheduled rechecks; shares `crew-settings-execution-continuous-confirm` confirmation modal when enabling from `Off` or `Observe`).
   - **Policy bounds form:** daily/run time budget (`timeBudgetSecs`), spend cap (`spendBudgetCents`), max concurrency (`maxConcurrency`), quiet hours window (`quietHoursStart`..`quietHoursEnd`), allowed workflows checklist (Counterexamples pilot + opt-in per `#6019`–`#6023`), allowed paths/tools summary, and **Approved runner digest** (`sha256:…` read-only monospace badge + verification status).
   - **Emergency control bar:** `Pause & Revoke` destructive button (`--bad` / `--color-danger`) requiring confirmation; cancels queued work, stops active workers, retains sanitized evidence, and suspends dispatch until a person re-enables.
2. **Return Briefing ledger** inside `ReturnBriefingCard` (`web/src/features/crew/nextgen/ReturnBriefingCard.tsx`, extending `crew-return-briefing`):
   - Deterministic SQLite-aggregated **Autonomous outcomes** strip placed directly below existing `Ledger outcomes` (`0` LLM calls): exact integer counters for `Investigated`, `Tested`, `Failed`, `Repaired`, `Independently verified`, `Skipped` (quiet hours / quota / budget), and `Spend` (`$X.XX` / cap).
3. **Needs You escalations** inside `NeedsYou` (`web/src/features/crew/needsyou/NeedsYou.tsx`, extending `inbox`):
   - Escalations grouped by `causeKey` (never N duplicate rows for repeated deliveries):
     - **2-attempt exhaustion:** `"Repair stopped after 2 attempts"` (shows owner + verifier run IDs, minimized counterexample, `Assign manually` / `Dismiss` actions).
     - **Restart recovery (`PausedUncertainEffect`):** `"Paused — prior effect uncertain after restart"` (amber `--wait` banner, unreconciled receipt ID, `Confirm effect & resume` / `Discard candidate` actions).
     - **Conflicting requirements:** `"Conflicting rules or specs"` (links directly to `crew-decisions-intent-debugger` or `crew-futures-conflict`).

| Surface | Existing repo contracts / routes | Planned `#6046`–`#6063` extensions |
| --- | --- | --- |
| Settings | `GET /api/crew/projects/{id}/maintenance` (`CrewMaintenanceState`), `POST .../maintenance/watcher` | `GET`/`PUT /api/crew/projects/{id}/maintenance/policy` (`MaintenancePolicy`, `MaintenanceMode`), `POST .../maintenance/revoke` (`RevokeMaintenanceResponse`) — Person-only `local_only` writes |
| Return Briefing | `GET /api/crew/projects/{id}/briefing` (`CrewReturnBriefing`, `BriefingItem`) | `MaintenanceBriefingSummary` field on `CrewReturnBriefing` (`investigated`, `tested`, `failed`, `repaired`, `independentlyVerified`, `skipped`, `spendCents`, `budgetCents`) |
| Needs You | `NeedsItem` (`web/src/features/crew/needsyou/model.ts`), `CrewRoutineReceipt` | `MaintenanceEscalation` (`causeKey`, `escalationKind`: `AttemptsExhausted \| PausedUncertainEffect \| ConflictingRequirements`, `repeatCount`, `receiptId`) |

### Theme tokens, accessibility, and motion

- **Tokens:** Mode pills use `--cx-preview-*` (`Off`), `--cx-working-*` (`Observe`/`Autonomous`), `--wait` (`Continuous` charge/scope notice, `PausedUncertainEffect`). `Pause & Revoke` uses `--bad` text + `--removal` hover; `Independently verified` uses `--good` / `--cx-done-*`.
- **Keyboard & ARIA:** Mode selector uses `role="radiogroup"` with arrow-key navigation; `Pause & Revoke` opens a `role="alertdialog"` focusing `Keep paused` / `Cancel` first (`Escape` closes with zero mutation). Grouped `NeedsYou` rows use `<details>` or disclosure button (`aria-expanded`) for repeat instances; focus restores to next item after resolution.
- **`prefers-reduced-motion`:** Disable pulse/spinner transitions on active-runner badges; state updates render immediately in `role="status"` (`aria-live="polite"`).

### States

| State | UI behavior |
| --- | --- |
| **Loading** | Skeleton rows inside `CrewSettingsPage` policy form and `ReturnBriefingCard` ledger strip (`aria-busy="true"`). Controls disabled until `CrewMaintenanceState` + policy resolve. |
| **Active cancellation** | After clicking `Pause & Revoke` (or mid-run revoke), banner reads `Cancelling active workers…`; queued rows show `Cancelled`; sanitized evidence links stay clickable. |
| **Restart recovery (`PausedUncertainEffect`)** | Amber warning card pinned at top of `NeedsYou` and `CrewSettingsPage` policy drawer: dispatch stays paused (`Pause` toggle locked on) until person reconciles the named receipt. |
| **Stale evidence** | Outcomes recorded against an older Git revision show `Stale · rev <short>` muted pill; excluded from current `Verified` count until revalidated. |
| **Empty** | Policy `Off` shows `"Maintenance is off for <project>."` Ledger shows all `0` counts with `"No autonomous runs recorded."` Needs You omits maintenance group. |
| **Error** | Missing runner digest or failed `PUT` shows inline `role="alert"` banner (`"Missing verified runner — dispatch blocked"`), preserving unsaved form inputs for retry; never marks blocked as pass. |

### Handoff acceptance criteria (`orbyn-designs`)

Author frames in `crew-designs.html`: `crew-settings-maintenance-policy`, `crew-settings-maintenance-narrow`, `crew-return-briefing-maintenance`, `inbox-maintenance-escalations`, `crew-maintenance-paused-uncertain`. Each frame must render in Light, Dark, and Dim, preserve existing `.app` chrome, and keep `Off` / `Observe` / `Autonomous` / `Continuous` + `Pause & Revoke` reachable in 1 click or Tab sequence from Project Crew Settings.

---

## Surface 2 — Bug Immunity (`#6019`)

### Crew IA placement and contracts

Embedded inside the existing Counterexamples project/thread surface (`counterexamples-designs.html` `cx-*` extension, `web/src/features/crew/counterexamples/`) as a collapsible **Immunity rules** section below `Findings` and `Comparisons` (never a separate page):
1. **Rule list (`cx-immunity-rules`):** Filterable by status pills `Proposed` (`--wait`), `Active` (`--good`), `Rejected` (`--bad`), `Retired` (`--sub` / muted). Clearly separates **Provisional executions** (automatic, data-only, non-binding) from **Accepted immunity rules** (person-approved).
2. **Transfer evidence diff (`cx-immunity-transfer-diff`):** Side-by-side 2-pane layout reusing `.ce-panes`:
   - **Left pane (Source fix):** Original finding + 3-step minimized trace (`Start work → Change ownership → Late completion`) + source commit/fixture digest.
   - **Right pane (Analogous target):** Matched target fixture (`billing`, `permission_polling`), mapped operations, reproduction count (`2/2 on parent rev`, `0/2 on fix rev`, `valid current-owner reply passes`).
3. **Effectiveness & false-positive ledger (`cx-immunity-ledger`):** Compact table showing `True catches`, `False positives` (clean-control alarms), `Authoring delta`, and `Runner digest`.
4. **Person-only decision bar:** `Accept rule`, `Reject`, `Retire` buttons gated by `FindingDecision`-style digest lock (`Person` middleware only). Provisional runs never display `Active` or enable auto-repair until accepted.

| Aspect | Existing repo contracts / routes | Planned `#6046`–`#6063` extensions |
| --- | --- | --- |
| Read project view | `GET /api/crew/projects/{id}/counterexamples` (`CounterexampleProject`) | Include `immunityRules: Vec<ImmunityRuleSummary>` + `provisionalCandidates` |
| Inspect / decide rule | `POST .../scenarios/{scenario}/accept`, `.../retire` (`ScenarioDecision`) | `GET /api/crew/projects/{id}/counterexamples/immunity/{rule_id}` (`ImmunityRuleDetail`, `TransferEvidenceDiff`, `EffectivenessLedger`), `POST .../accept \| .../reject \| .../retire` (`ImmunityDecisionRequest` with `digest`) |

### Theme tokens, accessibility, and motion

- **Tokens:** Status pills reuse `--cx-waiting-*` (`Proposed`), `--cx-done-*` (`Active`), `--cx-failed-*` (`Rejected`), `--cx-preview-*` (`Retired`). Transfer diff highlights added target steps with `--addition` and invalidated/old-owner actions with `--removal`.
- **Keyboard & ARIA:** Rule filter tabs use `role="tablist"` (`ArrowLeft`/`ArrowRight`); selecting a rule updates the detail region (`aria-live="polite"` summary) or opens dialog (`aria-labelledby`). `Accept` / `Reject` / `Retire` buttons sit in consistent order at bottom of detail card; `aria-pressed` / confirmation status renders in `.cx-saved` (`role="status"`).
- **`prefers-reduced-motion`:** Matches `cx-motion`: Play controls on source/target replay panes are replaced by `Step back` / `Step forward`; both panes step synchronously with zero cross-fade.

### States

| State | UI behavior |
| --- | --- |
| **Loading** | `.ce-skel` placeholder bars inside rule rows and 2-pane transfer diff (`aria-busy="true"`). |
| **Active cancellation** | Mid-search transfer check shows `Cancelled` muted pill + partial fixture coverage (`"3 of 5 fixtures checked — not a pass"`). |
| **Restart recovery (`PausedUncertainEffect`)** | If service restarted mid-provisional check, rule stays `Proposed (unreconciled)` with amber notice; `Accept rule` remains disabled until replay completes cleanly. |
| **Stale evidence** | When target fixture or source revision changes, rule badge switches to `Needs replay` (`--wait`); `Accept rule` disabled; prior transfer diff preserved read-only. |
| **Empty** | `"No immunity rules proposed yet."` Explains that confirmed Counterexamples fixes trigger analogous searches automatically when enabled. |
| **Error** | Missing runner or unverified fixture digest shows `.ce-banner` (`"Runner unavailable — no transfer verdict recorded"`), offering `Retry` only. |

### Handoff acceptance criteria (`orbyn-designs`)

Author frames in `counterexamples-designs.html`: `cx-immunity-rules`, `cx-immunity-transfer-diff`, `cx-immunity-ledger`, `cx-immunity-narrow` (`390px`, stacked `.ce-panes`, full-width equal-weight decision buttons). Must verify Light/Dark/Dim and `cx-keyboard` focus-order parity.

---

## Surface 3 — Future State Simulator (`#6020`)

### Crew IA placement and contracts

Embedded inside the existing Futures dialog and report (`crew-designs.html` `crew-futures-rehearse`, `web/src/features/crew/futures/Futures.tsx` & `Report.tsx`):
1. **Upgrade rehearsal timeline (`crew-futures-upgrade-timeline`):** 5-step horizontal stepper (vertical list on narrow `390px`):
   `1. Seed vA` → `2. Upgrade to vB` → `3. Save & interrupt write` → `4. Reopen vA` → `5. Return vB`.
   Each step shows durable stored value + compatibility verdict (`Pass` / `Refused` / `Lost update`) alongside an uninterrupted clean-control row for direct comparison.
2. **Highlighted `firstDivergentWrite` marker:** Distinct amber/red callout row pinning the exact write operation (`writeOp`, `field`, `expected` vs `observed`, `reproduced: 2/2`) where vA/vB state first diverges from the clean control.
3. **Fail-closed downgrade refusal badge (`crew-futures-upgrade-refusal`):** Explicit `--good` (`Fail-closed verified`) or `--bad` (`Unsafe write allowed`) badge stating whether unsupported downgrade refused *before* mutating storage, plus a `Desktop binary unavailable — store fixtures only (desktop recovery unverified)` muted notice when full binaries are absent.
4. **Minimized replay steps:** Numbered ordered list (`<ol>`) matching `Report.tsx` steps, collapsible raw durable-state diff.
5. **Stale-revision invalidation banner (`crew-futures-upgrade-stale`):** Pinned amber banner when Git HEAD advances past `experiment.originRevision` (`"Git HEAD moved since this rehearsal — rerun against <head> before recording a decision"`).

| Aspect | Existing repo contracts / routes | Planned `#6046`–`#6063` extensions |
| --- | --- | --- |
| Preview / run / inspect | `POST /api/crew/projects/{id}/futures/preview`, `POST .../start`, `GET .../{experiment}` (`FuturesExperiment`, `FuturesOperation`) | Add `FuturesOperation::UpgradeRehearsal { fixture, fromVersion, toVersion }`; `UpgradeRehearsalReport` (`steps`, `cleanControlSteps`, `firstDivergentWrite`, `downgradeRefusalVerified`, `desktopRecoveryVerified`, `minimizedSteps`, `originRevision`, `headRevision`) |

### Theme tokens, accessibility, and motion

- **Tokens:** Timeline connectors use `--line`; `firstDivergentWrite` step card uses `--removal` fill + `--bad` border/label; clean-control pass uses `--good`; stale-HEAD banner uses `--cx-waiting-bg` / `--wait`.
- **Keyboard & ARIA:** Stepper uses `<ol>` with `aria-current="step"` on the inspected step; `Left`/`Right` (or `Up`/`Down` when stacked) moves selection across the 5 rehearsal steps, updating the step-detail panel without stealing focus.
- **`prefers-reduced-motion`:** Step transitions and state-diff reveals switch instantaneously (`transition: none; animation: none`); no auto-advancing timeline.

### States

| State | UI behavior |
| --- | --- |
| **Loading** | 5-step skeleton strip + disabled `Start` / `Record decision` buttons (`aria-busy="true"`). |
| **Active cancellation** | Cancelling mid-rehearsal (`POST .../cancel`) freezes completed steps, marks remaining steps `Cancelled`, labels partial trace `"Stopped before return to vB — not a verdict"`. |
| **Restart recovery (`PausedUncertainEffect`)** | Reopening Futures after host crash mid-disposable rehearsal labels the interrupted run `Interrupted (disposable profile retained for inspection)` with `Discard & rerun` vs `Inspect partial log`. |
| **Stale evidence** | Git HEAD changed since `originRevision`: amber banner locks `Record decision` (except `Defer` / `Dismiss`) until a fresh rehearsal runs on current HEAD. |
| **Empty** | `"No upgrade rehearsals run for this revision."` Primary CTA: `Rehearse upgrade` (preview-first). |
| **Error** | Disposable store init failure or missing fixture shows `role="alert"` inline error (`"Rehearsal blocked — no files modified"`). |

### Handoff acceptance criteria (`orbyn-designs`)

Author frames in `crew-designs.html`: `crew-futures-upgrade-timeline`, `crew-futures-upgrade-refusal`, `crew-futures-upgrade-stale`, `crew-futures-upgrade-narrow` (`390px`). Must align with `crew-futures-rehearse` sidebar/dialog chrome across Light, Dark, and Dim.

---

## Surface 4 — Architectural Intent Debugger (`#6021`)

### Crew IA placement and contracts

Embedded inside the **Living Engineering Memory (Decisions)** detail drawer (`crew-designs.html` `crew-futures-history` / `ProjectDecisions` in `web/src/features/crew/futures/Decisions.tsx` and `ActivityRecords.tsx`):
1. **Premise status chips (`crew-decisions-intent-debugger`):** Each premise/assumption linked to a `CrewDecisionVersion` renders a mandatory epistemic chip:
   - `DocumentedFact` (`--good` / `--cx-done-*`) — backed by cited ADR, commit, or spec section
   - `MeasuredObservation` (`--blue` / `--cx-working-*`) — backed by bound check/benchmark run + revision
   - `Hypothesis` (`--wait` / `--cx-waiting-*`) — unverified expectation or raised threshold awaiting confirmation
   - `Unknown` (`--bad` / `--cx-failed-*`) — missing citation or unobserved consumer
2. **Explicit empty-rationale callout (`crew-decisions-intent-unknown`):** When source citation is absent or removed, render an unmissable amber/red callout: **`"Unknown — citation missing (never inferred from code)"`**. Never synthesize or display model-guessed intent.
3. **Remaining consumer obligations list:** Table/list of bound consumers (`consumerId`, `scope`, `obligation`, `premiseStatus`, `checkId`, `revision`) showing e.g. `Cache limit relaxed (Hypothesis)` alongside `Offline consumer obligation still required (MeasuredObservation)` and `Third consumer (Unknown)`.
4. **Read-only enforcement badge:** Persistent header pill **`"Read-only analysis · Human amendment required"`** — bots/debugger can challenge or attach observations, never mutate or supersede a `CrewDecision`. Existing `Revise` (`Supersede`) and `Delete` controls remain Person-only.

| Aspect | Existing repo contracts / routes | Planned `#6046`–`#6063` extensions |
| --- | --- | --- |
| Read / revise decisions | `GET /api/crew/projects/{id}/decisions`, `POST .../supersede`, `POST .../evidence` (`CrewDecision`, `CrewDecisionVersion`, `CrewDecisionEvidence`) | `GET /api/crew/projects/{id}/decisions/{decision_id}/intent-trace` (`IntentTraceReport`: `premises: Vec<PremiseClassification>`, `rationaleStatus: PremiseStatus`, `citationMissing: bool`, `consumerObligations: Vec<ConsumerObligation>`, `readOnly: true`) |

### Theme tokens, accessibility, and motion

- **Tokens:** Epistemic chips use high-contrast Light/Dark/Dim pairs (`--cx-done-*`, `--cx-working-*`, `--cx-waiting-*`, `--cx-failed-*`) with distinct text labels (never icon/color alone). Read-only badge uses `--cx-preview-bg` / `--cx-preview-text` + lock icon (`aria-hidden="true"`).
- **Keyboard & ARIA:** Premise chips and consumer rows live in semantic `<dl>` / `<table>` with `scope="col"` headers; `Unknown — citation missing` renders with `role="note"` (or `role="alert"` if triggered during active challenge). Opening/closing the detail drawer traps or moves focus to the drawer heading and restores focus to the triggering decision row on close (`Escape`).
- **`prefers-reduced-motion`:** Drawer opens/closes without slide animation (`--dock: 0ms` override).

### States

| State | UI behavior |
| --- | --- |
| **Loading** | Skeleton premise chips + consumer table rows inside detail drawer (`aria-busy="true"`). |
| **Active cancellation** | Cancelling a dependency-recheck run preserves previously recorded premise classifications and marks the interrupted check `Cancelled — obligations unverified`. |
| **Restart recovery (`PausedUncertainEffect`)** | If premise recheck paused across restart, shows amber banner `"Recheck paused after restart — obligations reflect last completed revision"`; read-only invariants stay intact. |
| **Stale evidence** | Matches `crew-decision-callout` (`testedRevision !== originRevision`): marks `MeasuredObservation` chips `Stale` (`--wait`) and links `Revalidate` (check-only, never auto-amend). |
| **Empty** | Decision with zero bound consumers shows `"No consumer obligations mapped"` + explicit `Unknown — citation missing` if `rationale` / citation is blank. |
| **Error** | Failed trace fetch shows inline error + `Retry`, keeping existing `CrewDecisionVersion` summary and `Supersede` button usable. |

### Handoff acceptance criteria (`orbyn-designs`)

Author frames in `crew-designs.html`: `crew-decisions-intent-debugger`, `crew-decisions-intent-unknown`, `crew-decisions-intent-narrow` (`390px`). Verify exact contrast on all 4 epistemic chips in Light, Dark, and Dim.

---

## Surface 5 — Autonomous Complexity Reduction (`#6022`)

### Crew IA placement and contracts

Embedded inside the existing `RealityCompareCard` (`crew-designs.html` `crew-reality-compare`, `web/src/features/crew/nextgen/RealityCompareCard.tsx` and `RealityRecord.tsx`):
1. **Complexity delta rows inside `.cng-table`:** Added directly under existing hard gates (`Functional`, `Existing tests`, `Migration`, `Security`, `Offline`, `Accessibility`, `Latency p95`, `Memory peak`):
   - **Decision points (all touched fns + extracted helpers):** e.g. `Baseline: 24` vs `Shared helper: 17 (-29%, incl. +5 helper pts)` vs `Shortcut: 11`. Explicitly includes extracted helper totals so complexity cannot be hidden in helper functions.
   - **Dependencies delta:** `+0 deps` (`--good`) or `+1 dep` (`--bad` / `--wait` if new dependency added).
   - **20% threshold badge:** `Meets >= 20% reduction` or `Below threshold (< 20%)` (neutral ink, never an AI-preference badge).
2. **Rejected shortcut / cancellation warning badges (`crew-reality-complexity-rejected`):** Candidates that drop cancellation handling, exceed timeout budget, or fail any hard gate render a red **`Rejected · Cancellation dropped`** or **`Rejected · Gate failed`** pill in the column header and highlight the failing gate row (`--removal` / `--bad`).
3. **Human-only adoption handoff:** Retains `RealityCompareCard` rule — **zero "AI recommends" or auto-merge buttons**. Owner inspects the passing candidate (`Inspected candidate` region) and chooses `Open candidate branch for review` (creates/links normal review PR; never auto-applies).

| Aspect | Existing repo contracts / routes | Planned `#6046`–`#6063` extensions |
| --- | --- | --- |
| Reality run matrix | `GET /api/crew/projects/{id}/reality/{run_id}`, `POST .../import`, `POST .../cancel` (`CrewRealityRun`, `CrewRealityCandidate`) | Extend `CrewRealityCandidate` with `complexityMetrics?: ComplexityComparisonMetrics` (`baselineDecisionPoints`, `candidateDecisionPoints`, `extractedHelperDecisionPoints`, `totalDecisionPoints`, `deltaPercent`, `dependencyDelta`, `cancellationPreserved`, `rejectionReasons: Vec<String>`) |

### Theme tokens, accessibility, and motion

- **Tokens:** Rejected candidate columns tint header/failing cell with `--cx-failed-bg` / `--cx-failed-text` (`--color-dangerSoft` / `--color-danger`); passing delta >= 20% uses `--cx-done-text` (`--good`); disagreeing checks or missing coverage use `--cx-waiting-*` (`--wait` + `"Trade-off — baseline kept"`).
- **Keyboard & ARIA:** Matrix uses semantic `<table>` with `scope="col"` (candidates) and `scope="row"` (metrics); `Decision points` row includes `aria-description` or visible sub-line `"Includes extracted helpers"` so screen readers never misread partial counts. Narrow (`390px`) preserves horizontal table scroll region with `tabindex="0"` and `aria-label="Candidate comparison matrix"` or stacked candidate cards.
- **`prefers-reduced-motion`:** Zero transition/shimmer on matrix updates; `Inspected candidate` detail opens immediately.

### States

| State | UI behavior |
| --- | --- |
| **Loading** | `.cng-table` renders `Queued` / `Running` muted tags (`—`) in candidate columns until measurements import completes. |
| **Active cancellation** | Clicking `Cancel run` switches run banner to `Comparison cancelled`; candidate columns lock at `Cancelled`; partial decision-point deltas labeled `"Incomplete — baseline kept"`. |
| **Restart recovery (`PausedUncertainEffect`)** | Interrupted simplification candidate shows `Unreconciled after restart` warning tag; `Open candidate branch for review` stays disabled until re-measured on frozen `baseRevision`. |
| **Stale evidence** | If repo HEAD advances past `run.baseRevision`, banner adds `Stale base rev` amber tag; blocks adoption handoff until re-run on current revision. |
| **Empty** | Zero simplification runs shows `"No complexity comparisons recorded for this feature."` + `Start comparison` disclosure. |
| **Error** | Missing coverage or disagreeing checks renders `.cng-card-amber` (`"Checks disagreed or coverage missing — keeping baseline"`), never declaring a winner. |

### Handoff acceptance criteria (`orbyn-designs`)

Author frames in `crew-designs.html`: `crew-reality-complexity-delta`, `crew-reality-complexity-rejected`, `crew-reality-complexity-narrow` (`390px`). Must preserve `RealityCompareCard` zero-AI-preference wording (`"Comparison complete · Owner decision required"`).

---

## Surface 6 — Engineering Time Machine (`#6023`)

### Crew IA placement and contracts

Embedded inside the **Project Workspace / Regression Investigation** drawer (`crew-designs.html` `crew-workspaces-takeover` / `WorkspacesCard.tsx` and `ActivityRecords.tsx`, triggered from a discovered regression or investigation action):
1. **Trust & isolation header badge:** Persistent `--good` / `--blue` pill: **`"Disposable checkout · Source Git history untouched"`** (`worktreePath` shown in `.cng-mono`, never the user's primary branch).
2. **Bounded commit replay strip (`crew-workspace-time-machine`):** Horizontal commit chain (vertical list on `390px`) replaying post-target commits without the reverted change:
   - **`survivingCapabilities`** list (e.g. `Search capability · Check passed`) with `--good` pill + linked check ID.
   - **`firstIncompatibleCommit`** marker (`--bad` pill + commit short SHA + title, e.g. `Export depends on removed cache`) where replay halts deterministically without guessing conflict resolution.
3. **Read-only dependency trace & redacted conflict hunk preview (`crew-workspace-time-machine-conflict`):**
   - When replay stops at `firstIncompatibleCommit`, renders a read-only dependency trace (`Target commit` → `Dependent symbols/files` → `Broken check`) and a redacted unified diff hunk (`--addition` / `--removal` with line numbers, read-only `<pre>`, secrets scrubbed via `orbyn-redaction`).
4. **Direct `git revert` comparison:** Side-by-side summary comparing **Tip** vs **Direct `git revert`** (shows capabilities lost by naive revert) vs **Time Machine replay** (shows surviving capabilities + isolated conflict boundary). Action button: `Export read-only report` / `Discard disposable checkout` (never `Apply` or `Rewrite source branch`).

| Aspect | Existing repo contracts / routes | Planned `#6046`–`#6063` extensions |
| --- | --- | --- |
| Workspace & replay | `GET /api/crew/projects/{id}/workspaces`, `DELETE .../workspaces/{workspace_id}` (`CrewWorkspacesState`, `CrewRoleWorkspace`) | `POST /api/crew/projects/{id}/workspaces/time-machine` (`StartTimeMachineRequest`: `targetCommit`, `maxCommits`, `checkIds`), `GET .../time-machine/{run_id}` (`TimeMachineReport`: `disposableWorktree`, `sourceBranchUntouched: true`, `survivingCapabilities`, `firstIncompatibleCommit`, `dependencyTrace`, `redactedConflictHunk`, `directRevertComparison`), `POST .../time-machine/{run_id}/cancel`, `DELETE .../time-machine/{run_id}` |

### Theme tokens, accessibility, and motion

- **Tokens:** Trust badge uses `--cx-working-*` or `--cx-done-*`; `survivingCapabilities` uses `--good`; `firstIncompatibleCommit` uses `--bad` + `--removal` diff background; direct `git revert` lost-capability warning uses `--wait`.
- **Keyboard & ARIA:** Commit replay strip is an `<ol aria-label="Bounded commit replay">` with arrow-key or `Tab` navigation across commit nodes; selecting `firstIncompatibleCommit` reveals the read-only conflict hunk (`<pre tabindex="0" aria-label="Redacted conflict hunk">`).
- **`prefers-reduced-motion`:** Replay progress updates immediately per commit step without sliding/pulsing indicators.

### States

| State | UI behavior |
| --- | --- |
| **Loading** | Replay strip shows queued commit placeholders (`aria-busy="true"`) + `Cancel replay` button focused/reachable. |
| **Active cancellation** | Stops worker, preserves completed `survivingCapabilities` up to the cancelled commit, marks remaining commits `Cancelled`, and keeps `Discard disposable checkout` enabled. |
| **Restart recovery (`PausedUncertainEffect`)** | If service restarted while disposable checkout was mid-replay, labels workspace `Paused after restart — source branch untouched` with `Resume replay` or `Tear down disposable checkout`. |
| **Stale evidence** | If source branch HEAD moved past the replay's `tipRevision`, displays amber banner `"Source branch advanced — replay reflects <tipRevision>"` with `Rerun on current HEAD`. |
| **Empty** | `"No regression replay active."` Shows target commit input + `Start bounded replay` button. |
| **Error** | Checkout failure or unreadable conflict hunk shows `role="alert"` inline error (`"Replay stopped — disposable workspace cleaned up"`). |

### Handoff acceptance criteria (`orbyn-designs`)

Author frames in `crew-designs.html`: `crew-workspace-time-machine`, `crew-workspace-time-machine-conflict`, `crew-workspace-time-machine-narrow` (`390px`). Verify Light, Dark, and Dim contrast on diff hunks, `firstIncompatibleCommit` markers, and the `"Disposable checkout — source Git history untouched"` trust badge.
