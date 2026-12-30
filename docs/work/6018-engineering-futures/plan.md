# Autonomous maintenance and five engineering experiments for Crew

[Parent tracker #6018](https://github.com/orbyn-dev/orbyn-engineering/issues/6018) · Implementation and acceptance · [Baseline 5673911aaf](https://github.com/orbyn-dev/orbyn-engineering/tree/5673911aafdefa3cadeeaae9f7ead944b6e7e574)

Can a fix teach us where the next failure will occur? Can a maintainer remove an old design choice without losing behavior that later work depends on? Each experiment asks for a reproducible example that would change an engineer’s decision. The thresholds below describe the pilot acceptance criteria.

## Delivery status

The six workflows, project policy, scheduler, Crew panels and recovery controls are on [main](https://github.com/orbyn-dev/orbyn-engineering/tree/54bb1e893a8c06f6afc8d5477526bc110d6e9d59). The [tracker](https://github.com/orbyn-dev/orbyn-engineering/issues/6018) lists the merged changes. Migration 173 preserves existing steps 171 and 172.

Follow the [setup guide](https://github.com/orbyn-dev/orbyn-engineering/blob/main/docs/crew-autonomous-maintenance.md) once per trusted project. Select all six workflows and grant the required paths, tools and budgets. Time Machine needs one explicit test profile. Existing projects remain off. Production rollout and adoption of proposed changes are separate decisions.

All 37 maintenance tests passed on macOS and Windows. The combined macOS maintenance and Counterexamples suite passed 167 tests with two optional tests skipped. The historical rule transfer benchmark passed separately. The [merged CI run](https://github.com/orbyn-dev/orbyn-engineering/actions/runs/52757801635) passed 14,435 web tests and both Linux Rust shards. See [#6018](https://github.com/orbyn-dev/orbyn-engineering/issues/6018) for the Windows timeout, macOS runner availability and later Explorer test correction.

The cross-feature tests now check the same stale completion across an upgrade and follow a decision citation into replay (#6152). Bug Immunity recognizes a supported voice ownership change with its redial regression test and proposes a provisional rule (#6155). Unknown patterns still need evidence.

Provisional repairs use an isolated writer, a read-only Reviewer and two observations of the same repair commit (#6157). The pilot used scripted drivers and disposable Git checkouts. A live project must provide a trusted runner and build pipeline for stamped repair variants. Scheduled checks of active scenarios report findings only. Compatibility with historical packaged binaries remains unverified.

## Original pilot criteria

The following sections describe the starting assumptions and acceptance tests for the pilots. Use the setup guide above for current behavior.

## Autonomous Engineering Maintenance

[P0 foundation · #6038](https://github.com/orbyn-dev/orbyn-engineering/issues/6038) · Crew runtime and verification engineers · [Crew owners](../../../crates/orbyn-core/src/crew/README.md) · [Maintenance and routines](https://github.com/orbyn-dev/orbyn-engineering/issues/3805)

A maintainer enables a policy once per trusted project, choosing workflows, allowed paths and tools, worker roles, time and cost limits, concurrency, quiet hours and any scheduled checks. Existing projects keep their settings until enabled. Reuse Crew observations, runner leases, conditional routines, feature health, repair proposals and the return briefing. Keep policy changes on the local Person routes.

| Proposed mode | What happens without another click |
| --- | --- |
| Observe | Discover affected work, run authorized read-only or sandboxed checks and report findings. Compare existing revisions or supplied candidates only. Report missing candidates. No repairs, edits, publication or policy changes. |
| Autonomous | Run permitted checks on events, reproduce failures and prepare authorized repairs in isolation. A separate verifier checks the result. |
| Continuous | Add periodic revalidation of watched behavior to Autonomous. Coalesce overlapping runs and honor the same budgets. |

| Workflow | Event and automatic action |
| --- | --- |
| [Counterexamples](../../counterexamples.md) | A correction or confirmed failure produces a provisional scenario. Validate, replay and shrink it. |
| [Bug Immunity](#bug-immunity) | A confirmed fix triggers a search for the same failure in other eligible fixtures. |
| [Future State Simulator](#future-state-simulator) | A migration, persistence or lifecycle change triggers an upgrade, interrupted write and recovery rehearsal. |
| [Architectural Intent Debugger](#architectural-intent-debugger) | A dependency or documented premise changes. Recheck the affected decisions and consumers. |
| [Autonomous Complexity Reduction](#autonomous-complexity-reduction) | A feature completes or crosses a configured complexity threshold. Compare simplifications against the baseline. |
| [Engineering Time Machine](#engineering-time-machine) | A reproducible regression or an explicit investigation request starts a bounded revision replay. |

**Start with Counterexamples.** Today only accepted scenarios run. Add a restricted execution path for provisional cases that pass the existing schema, fixture digest, operation allowlist and budget checks. A correction is input data. It cannot supply executable commands, grant permissions or create a binding rule. Preserve the existing acceptance path for permanent decisions. An inconclusive run cannot justify a repair.

**Dispatch without borrowing human authority.** Existing routine receipts do not launch workers. Route eligible observations to a policy-checked Crew job with scoped worker authority. Never impersonate a person or automatically approve a pending receipt. For repeatable eligible findings, reuse the existing owner and verifier loop, including the unseen timing variation. Reject calibration fixtures. A missing runner, roster or verifier is a blocked result, never a pass.

**Run safely.** Persist a job identity from project, workflow, source revision, triggering evidence and policy version. Include the scheduled interval for periodic checks. Claim a single lease, coalesce duplicate deliveries and carry the original event through descendant jobs. A repair or verifier result can advance its own job but cannot recursively start another repair chain. Reconcile receipts after restart before retrying. Pause when a previous action may have occurred and its result is unknown.

Recheck project trust, scope, permissions, available budget and revision at dispatch and before each action. Defer during quiet hours or a temporary quota hold and resume automatically when eligible. Revocation cancels queued work, stops active workers and preserves sanitized evidence. Superseded results cannot restore current health. Limit repairs to two attempts per affected feature and source revision across restarts. A different bot repeats the failing case and controls against the proposed change. Require recorded evidence before marking a candidate verified. Keep the original feature invalidated until its actual revision passes. Never publish code, merge, deploy or change policy automatically.

**Pilot and stop condition.** Close #6038 on the policy and this unattended Counterexamples pilot. The six-workflow integration check belongs to #6018. In Autonomous mode with a seeded fixture defect, deliver the same correction twice while switching between two issue details. Restart the service after the first replay. Require one logical job, a minimized failing schedule, an isolated candidate and independent verification without a launch or acceptance click. Repeat with a clean control, a revoked grant, an exhausted budget and a failing verifier. Require zero unauthorized actions and no third attempt. If deduplication or revocation fails, suspend dispatch and retain the evidence for review.

Summarize successful checks, skipped work, costs and verified local proposals in the return briefing. Use Needs you only when a person can resolve a blocker, such as conflicting requirements, missing authority, uncertain prior effects or exhausted repair attempts. Group repeats by cause and offer the evidence and the decision needed.

## Bug Immunity

[P0 · #6019](https://github.com/orbyn-dev/orbyn-engineering/issues/6019) · Crew verification engineer · [Counterexamples](../../counterexamples.md)

An [old voice session stopped a new call](https://github.com/orbyn-dev/orbyn-engineering/commit/09b225ae81). A [late billing response restored revoked access](https://github.com/orbyn-dev/orbyn-engineering/commit/d378272dd3). Both suggest the same rule. When ownership changes, a late completion must leave the new owner alone.

Existing scenarios explore event order within known fixtures. Start with the voice fix and express its rule using three steps. Start work, change ownership, deliver the old completion. Give the runner approved operations for billing and [permission polling](https://github.com/orbyn-dev/orbyn-engineering/commit/abcfa5eac3), withholding the target fixes and their regression tests. Have it select the corresponding steps and shrink any failure.

**Advance if** both historical failures reproduce twice on their respective parent revisions, disappear on the fixes and still allow a valid late reply from the current owner to complete. Report false alarms on the controls and compare authoring time with writing two direct tests. If each target needs its own expected sequence, keep the direct tests and stop claiming automatic transfer.

## Future State Simulator

[P0 · #6020](https://github.com/orbyn-dev/orbyn-engineering/issues/6020) · Storage and release engineer · [Store](../../../crates/orbyn-store/src) and [rollback rehearsal](../../../crates/orbyn-core/src/crew/ops/rollback_rehearsal.rs)

A [newer Crew setup save](https://github.com/orbyn-dev/orbyn-engineering/commit/6b985d9f20) and a [delayed read](https://github.com/orbyn-dev/orbyn-engineering/commit/a3b78046ee) complicated recovery. These incidents motivate a separate question about upgrades. Which write first makes returning to the previous build unsafe?

Create a disposable profile on version A. Upgrade to B, save a newer choice, interrupt the next write, then reopen with A and return to B. Compare with an uninterrupted run. Record durable values and any explicit compatibility refusal after each step.

**Advance if** a seeded lost update yields the same first damaging write twice, the clean control retains the latest committed choice and an unsupported downgrade refuses before writing. If compatible binaries are unavailable, replay only the store fixtures and mark desktop recovery unverified. Expand to longer histories and offline devices only after this sequence works.

## Architectural Intent Debugger

[P1 · #6021](https://github.com/orbyn-dev/orbyn-engineering/issues/6021) · Crew decisions engineer · [Decisions and maintenance](../../../crates/orbyn-core/src/crew/README.md)

Crew already links versioned decisions to checks and detects stale evidence. Test whether an engineer can distinguish an obsolete premise from a still-useful safeguard. Seed a documented cache rule justified by a request limit. Give one consumer a separate offline requirement.

Run the same workload with and without caching under the original and raised limits. Include disconnected reads. Trace each observation to its decision, revision, consumer and check.

**Advance if** the report identifies the relaxed limit, preserves the offline obligation and labels an undocumented third consumer unknown. Remove the source citation and require the rationale to become unknown too. If it infers intent from code alone, retain a manual decision review. Only a person may amend a rule.

## Autonomous Complexity Reduction

[P1 · #6022](https://github.com/orbyn-dev/orbyn-engineering/issues/6022) · Maintenance engineer and independent reviewer · [Reality comparisons](../../../crates/orbyn-core/src/crew/reality)

Reality already compares measured candidates. Test whether it can reject a smaller but worse implementation. Freeze a fixture with duplicate retry paths, a cancellation case and a timeout budget. Compare the unchanged baseline, a shared retry helper and a deliberately shorter candidate that drops cancellation.

**Advance if** the comparison rejects the unsafe shortcut and identifies a candidate that reduces total decision points across all touched functions by at least 20% without adding dependencies, exceeding the budget or changing observed results. Count extracted helpers too. If checks disagree or coverage is missing, report the trade-off and keep the baseline. Passing applies only to measured behavior. A reviewer decides whether to propose a patch.

## Engineering Time Machine

[Research · #6023](https://github.com/orbyn-dev/orbyn-engineering/issues/6023) · Workspace engineer · [Project workspaces](../../../crates/orbyn-core/src/project/workspace) and [snapshot behavior](../../snapshots.md)

A revert can remove behavior introduced after the decision under investigation. Build a synthetic history that adds a cache, then adds search and export. Replay the later changes without the cache in a disposable checkout. Compare the result with both the current tip and a direct revert.

**Advance if** the report identifies which later capabilities survive, links each to a check and stops at the first deliberately conflicting commit. Require search to survive independently and flag the cache-dependent export change. Preserve the conflicting inputs for inspection. If replay requires guessing how to resolve a conflict, offer a read-only dependency trace. Never rewrite the source branch.

## Delivery map

Continue the existing work in place. Engine work can proceed independently. Each runtime needs its engine and the [#6038](https://github.com/orbyn-dev/orbyn-engineering/issues/6038) policy for unattended acceptance. The combined test in [#6037](https://github.com/orbyn-dev/orbyn-engineering/issues/6037) requires all five runtimes and the Counterexamples pilot.

| Workflow | Engine | Runtime |
| --- | --- | --- |
| Bug Immunity | [#6027](https://github.com/orbyn-dev/orbyn-engineering/issues/6027) | [#6028](https://github.com/orbyn-dev/orbyn-engineering/issues/6028) |
| Future State Simulator | [#6029](https://github.com/orbyn-dev/orbyn-engineering/issues/6029) | [#6030](https://github.com/orbyn-dev/orbyn-engineering/issues/6030) |
| Architectural Intent Debugger | [#6031](https://github.com/orbyn-dev/orbyn-engineering/issues/6031) | [#6032](https://github.com/orbyn-dev/orbyn-engineering/issues/6032) |
| Autonomous Complexity Reduction | [#6033](https://github.com/orbyn-dev/orbyn-engineering/issues/6033) | [#6034](https://github.com/orbyn-dev/orbyn-engineering/issues/6034) |
| Engineering Time Machine | [#6035](https://github.com/orbyn-dev/orbyn-engineering/issues/6035) | [#6036](https://github.com/orbyn-dev/orbyn-engineering/issues/6036) |

## Review and delivery

1. **Before building**, obtain maintainer agreement for each addition beyond [parity](../../parity.md). Record the owner, revision, baseline, run budget and stop condition in its issue. Use existing fixtures and reports first. Land the policy and Counterexamples pilot first, then enable each workflow only after its controls pass.
2. **For an approved pilot**, branch separately from main. Use synthetic local inputs, disposable storage and bounded execution. Exclude credentials, live services and user worktrees. On cancellation, stop workers, retain sanitized evidence and discard only experiment-owned state. Record missing runners as blocked.
3. **Before integration**, enable the project once and inject each event above through its real producer. Confirm six automatic outcomes and no per-run prompts. In Observe, require check reports with zero edits. In Continuous, verify one scheduled recheck after an idle interval. Replay a transferred late-write scenario across a simulated upgrade. Verify the same failure boundary and confirm that changing the revision invalidates the earlier result. Record macOS and Windows evidence separately. Document Linux service coverage where relevant.
4. **At review**, link the exact revisions, reproduction steps, controls, failures and remaining uncertainty from each issue. Record proceed, revise or stop with a reason. Review briefing clarity and alert volume after the working demonstration. Route approved visible changes through Product UI/UX Design, then schedule a separate usability and accessibility pass. Keep this planning branch out of production.

## Historical pilot evidence

This pre-merge snapshot records the original branches and test conditions. The delivery status above supersedes its counts, migration numbering and launch claims.

### 1. Original draft branches


| Initiative | PR | Branch → Base | Size | Scope / Notes |
| --- | --- | --- | --- | --- |
| `#6038` Maintenance | `#6046` | `feat/6038-maintenance-policy-engine` → `main` | 494L | Policy & budget engine |
| `#6038` Maintenance | `#6047` | `feat/6038-maintenance-store-contracts` → `#6046` | 894L | Migration 171 + store & wire contracts |
| `#6038` Maintenance | `#6063` | `feat/6038-maintenance-runtime` → `#6047` | 1,988L | Runtime, Person routes, 10-step pilot + 9 controls |
| `#6038` Maintenance | `#6116` | `feat/6038-production-automation` → `#6063` | 1,997L | `Closes #6074`, Findings A/B/C (Continuous timer, restart reconciliation, real dispatch + verifier) |
| `#6019` Bug Immunity | `#6043` | `feat/6019-immunity-engine` → `main` | 494L | Rule transfer engine |
| `#6019` Bug Immunity | `#6050` | `feat/6019-immunity-benchmark` → `#6043` | 490L | Historical voice `09b225ae81` → billing `d378272dd3` & permissions `abcfa5eac3` benchmark (Node v26.13.1) |
| `#6019` Bug Immunity | `#6059` | `feat/6019-immunity-routes` → `#6050` | 1,876L | Contracts, lifecycle routes, fix trigger |
| `#6019` Bug Immunity | `#6110` | `feat/6019-immunity-prod-evaluator` → `#6059` | 1,471L | `Closes #6075`, Finding D (production evaluator) |
| `#6020` Future State | `#6041` | `feat/6020-future-state-engine` → `main` | 493L | Rehearsal engine |
| `#6020` Future State | `#6051` | `feat/6020-future-state-store-rehearsal` → `#6041` | 487L | Disposable SQLite `Store::open` rehearsal |
| `#6020` Future State | `#6058` | `feat/6020-future-state-routes` → `#6051` | 1,198L | Contracts, rehearsal route, migration trigger |
| `#6020` Future State | `#6115` | `feat/6020-future-state-completeness` → `#6058` | 1,803L | `Closes #6076`, Finding G (completeness & `StoreFixturesOnlyUnverified` honesty) |
| `#6021` Intent Debugger | `#6044` | `feat/6021-intent-debugger-engine` → `main` | 494L | Premise classification engine |
| `#6021` Intent Debugger | `#6048` | `feat/6021-intent-debugger-core` → `#6044` | 416L | Live `CrewDecision` + `CrewFeatureHealth` analysis |
| `#6021` Intent Debugger | `#6061` | `feat/6021-intent-debugger-routes` → `#6048` | 1,363L | Contracts, read-only route, trigger |
| `#6021` Intent Debugger | `#6109` | `feat/6021-intent-auto-discovery` → `#6061` | 1,372L | `Closes #6077`, Finding H (auto-discovery) |
| `#6022` Complexity | `#6045` | `feat/6022-complexity-engine` → `main` | 496L | Decision-point delta engine |
| `#6022` Complexity | `#6049` | `feat/6022-complexity-reality-core` → `#6045` | 485L | Read-only Git `CrewRealityRun` evaluation |
| `#6022` Complexity | `#6056` | `feat/6022-complexity-routes` → `#6049` | 1,182L | Contracts, route, trigger |
| `#6022` Complexity | `#6114` | `feat/6022-complexity-evidence-integrity` → `#6056` | 1,566L | `Closes #6078`, Finding E (evidence integrity) |
| `#6023` Time Machine | `#6042` | `feat/6023-time-machine-engine` → `main` | 493L | Bounded replay engine |
| `#6023` Time Machine | `#6053` | `feat/6023-time-machine-git-runtime` → `#6042` | 689L | Disposable Git checkout replay |
| `#6023` Time Machine | `#6057` | `feat/6023-time-machine-routes` → `#6053` | 686L | Contracts, route, regression trigger |
| `#6023` Time Machine | `#6113` | `feat/6023-time-machine-verification` → `#6057` | 1,093L | `Closes #6079`, Finding F (verification & read-only trace) |
| `#6037` Integration | `#6070` | `feat/6018-cross-feature-integration` → `#6063` | — | Merged staging base of all 6 stacks (retire/fast-forward to `main` after the 6 independent stacks land) |
| `#6037` Integration | `#6131` | `feat/6037-autonomous-workflows-e2e` → `#6070` | 1,981L | Real 6-workflow executors, `Continuous` revalidation, 5 restored `STATE_CHANGING` guards, Section 9 Scenarios 1–4 E2E |
| `#6037` Embedded UI | `#6085` | `feat/6018-crew-ui-integration` → `#6131` | 1,837L | `Part of #6080`; all 6 embedded React panels + real DTO alignment |
| Design (`orbyn-designs`) | `#1172` | `design/6018-engineering-futures` → `main` | — | 29 embedded Crew surface frames; Chrome Light/Dark/Dim 0 contrast/overlap/clip issues across 793 text rects |

### 2. Requirements traceability matrix (Section 3)

| Requirement | Owning issue | Production implementation | Actual production caller | Trigger | Persistent state | User-facing surface | Verification method | Evidence | Remaining gap | Status |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Finding A: `Continuous` timer & scheduler | `#6074` (`#6038`) | PR `#6116` maintenance scheduler + coalesced interval dispatch | Maintenance background listener & scheduler | Scheduled idle interval + watched-feature event | SQLite Migration `171` maintenance policy & job receipts | `CrewSettingsPage` (`Continuous` mode) + `ReturnBriefingCard` | Unit, integration & listener tests | `crew::maintenance` `26/26`, `crew::tests::background::listeners` `19/19` | Linux/Windows CI pending; Draft PR | Production-wired · Automatically triggered · Locally verified on macOS · CI pending on Linux & Windows · Ready for human merge review |
| Finding B: Restart reconciliation & `PausedUncertainEffect` | `#6074` (`#6038`) | PR `#6116` startup receipt reconciliation & uncertain-effect pause | Daemon startup & job dispatch pre-check | Service restart with in-flight / unreconciled receipt | SQLite Migration `171` receipts & pause checkpoints | `NeedsYou` (`PausedUncertainEffect`) + `CrewSettingsPage` | 10-step unattended pilot + restart injection | `crew::maintenance` `26/26`, `orbyn-store` `596/596` | Linux/Windows CI pending; Draft PR | Production-wired · End-to-end verified · Locally verified on macOS · CI pending on Linux & Windows · Ready for human merge review |
| Finding C: Real dispatch & independent verifier (`#6038` foundation) | `#6038` / `#6074` | PRs `#6046`, `#6047`, `#6063`, `#6116`, `#6131` (policy, budget, 2-attempt cap, verifier loop, `STATE_CHANGING` guards) | Crew maintenance dispatcher + Person routes | Eligible observation, CI failure, or repair completion | SQLite Migration `171` jobs, leases, attempts & briefing ledger | `CrewSettingsPage`, `ReturnBriefingCard`, `NeedsYou` | Pilot + 9 adversarial controls + route tests | `crew::maintenance` `26/26`, `orbynd --bin orbynd crew` `237/237` | Linux/Windows CI pending; Draft PR stack | Production-wired · Automatically triggered · End-to-end verified · Locally verified on macOS · CI pending on Linux & Windows · Ready for human merge review |
| Finding D: Bug Immunity production evaluator (`#6019`) | `#6019` / `#6075` | PRs `#6043`, `#6050`, `#6059`, `#6110` (rule transfer, benchmark, lifecycle routes, prod evaluator) | Counterexamples fix listener + `orbynd` immunity routes | Confirmed Counterexamples fix | Project preferences JSON (atomic delta accumulation) | Counterexamples embedded `Immunity` panel (`#6085`, `cx-immunity-*`) | Historical voice → billing/permissions replay + prod evaluator tests | `immunity` `9/9` default (`10/10` `--include-ignored`), `counterexamples` `119/119` | Linux/Windows CI pending; Draft PR stack | Production-wired · Automatically triggered · Locally verified on macOS · CI pending on Linux & Windows · Ready for human merge review |
| Finding G: Future State Simulator completeness (`#6020`) | `#6020` / `#6076` | PRs `#6041`, `#6051`, `#6058`, `#6115` (`Store::open` `vA→vB→interrupt→vA→vB`, downgrade refusal) | Maintenance migration listener + Futures routes | Migration, persistence, or lifecycle change | Disposable SQLite rehearsal + `FuturesExperiment` `originRevision` | Futures embedded upgrade timeline (`#6085`, `crew-futures-upgrade-*`) | Store-fixture rehearsal + revision invalidation tests | `crew::futures` `27/27`, `orbyn-store` `596/596` | `FutureStateBinaryCompatibility` = `StoreFixturesOnlyUnverified` until historical desktop binaries are supplied; Linux/Windows CI pending | Implemented · Production-wired · Locally verified on macOS · CI pending on Linux & Windows · Ready for human merge review |
| Finding H: Intent Debugger auto-discovery (`#6021`) | `#6021` / `#6077` | PRs `#6044`, `#6048`, `#6061`, `#6109` (premise classification, missing-citation `Unknown`, consumer discovery) | Maintenance dependency/premise listener + read-only Decisions route | Dependency or documented premise change | Read-only intent trace over `CrewDecision` + `CrewFeatureHealth` | Decisions drawer intent trace (`#6085`, `crew-decisions-intent-*`) | Premise + missing-citation + consumer obligation tests | `crew::decisions::intent` `7/7` | Linux/Windows CI pending; Draft PR stack | Production-wired · Automatically triggered · Locally verified on macOS · CI pending on Linux & Windows · Ready for human merge review |
| Finding E: Complexity Reduction evidence integrity (`#6022`) | `#6022` / `#6078` | PRs `#6045`, `#6049`, `#6056`, `#6114` (helper-inclusive decision points, cancellation-drop rejection) | Maintenance completion/threshold listener + Reality routes | Feature completion or complexity threshold crossing | `CrewRealityRun` / candidate complexity metrics | `RealityCompareCard` complexity delta (`#6085`, `crew-reality-complexity-*`) | Read-only Git `CrewRealityRun` + shortcut rejection tests | `crew::reality::complexity` `8/8` | Linux/Windows CI pending; Draft PR stack | Production-wired · Automatically triggered · Locally verified on macOS · CI pending on Linux & Windows · Ready for human merge review |
| Finding F: Engineering Time Machine verification (`#6023`) | `#6023` / `#6079` | PRs `#6042`, `#6053`, `#6057`, `#6113` (disposable checkout replay, read-only conflict trace) | Maintenance regression listener + Workspace Time Machine routes | Reproducible regression or explicit investigation request | Disposable Git checkout + read-only replay report (source untouched) | Workspace Time Machine drawer (`#6085`, `crew-workspace-time-machine-*`) | Synthetic history replay + conflict-stop tests | `crew::time_machine` `8/8` | Linux/Windows CI pending; Draft PR stack | Production-wired · Automatically triggered · Locally verified on macOS · CI pending on Linux & Windows · Ready for human merge review |
| Section 8: Embedded Crew UI & Design Frames | `#6080` | PR `#6085` (6 React panels + real DTO alignment) + `orbyn-designs#1172` (29 frames) | Existing Crew Settings, Briefing, Needs You, Counterexamples, Futures, Decisions, Reality, Workspaces | User navigation / DTO load via `#6046`–`#6063` routes | Client state synced to local `orbynd` SQLite/JSON APIs | 6 embedded Crew surfaces (Light/Dark/Dim, zero standalone dashboards) | `tsc`/`eslint`/`arch-check`, Vite build, Vitest, Chrome Light/Dark/Dim audit | `web` `1,266/1,266` files (`14,063/14,063`), `build` `913ms`, Chrome `0` issues (793 text rects; min contrast `4.51`/`5.29`/`6.07`) | Linux/Windows CI pending; Draft PRs | UI integrated · Locally verified on macOS · CI pending on Linux & Windows · Ready for human merge review |
| Section 9: Scenarios 1–4 E2E Integration | `#6037` | PRs `#6070` + `#6131` (real 6-workflow executors, `Observe`/`Autonomous`/`Continuous`, 5 `STATE_CHANGING` guards, cross-workflow chains) | Maintenance background runtime + real event producers | Single project enablement + live event injection across all 6 workflows | SQLite Migration `171`, `FuturesExperiment`, `CrewDecision`, `CrewRealityRun`, disposable worktrees | `ReturnBriefingCard`, `NeedsYou`, `orbynd` HTTP routes | Combined 6-workflow E2E + adversarial controls (`Observe` read-only, `Continuous` recheck, Immunity→Futures upgrade, Intent→Time Machine trace) | `orbyn-crew` `301/301`, `crew::maintenance` `26/26`, `crew::briefing` `32/32`, `orbynd` `237/237`, `engine-host` `543/543` | Linux/Windows CI & packaged historical desktop binaries pending; Draft PR | End-to-end verified · Automatically triggered · Locally verified on macOS · CI pending on Linux & Windows · Ready for human merge review |

### 3. Verified test & platform evidence (honest scope)

#### macOS local verification results

| Layer / Check | Observed Result | Scope covered |
| --- | --- | --- |
| `orbyn-crew` | `301/301` pass | Core workflow engines, policies, and guards |
| `orbyn-store` | `596/596` pass | Migration `171`, disposable `Store::open` rehearsal, persistence |
| `orbyn-core` (`crew::maintenance`) | `26/26` pass | Unattended 6-workflow E2E, `Observe`/`Autonomous`/`Continuous`, 10-step pilot + 9 adversarial controls |
| `orbyn-core` (`crew::counterexamples`) | `119/119` pass | Counterexamples core & provisional path |
| `orbyn-core` (`crew::counterexamples::immunity`) | `9/9` default (`10/10` `--include-ignored`) pass | Voice → billing/permissions transfer, parent failure & fix checks, valid current-owner replies |
| `orbyn-core` (`crew::futures`) | `27/27` pass | Future State Simulator rehearsal, downgrade refusal, revision invalidation |
| `orbyn-core` (`crew::decisions::intent`) | `7/7` pass | Premise classification, missing-citation `Unknown`, consumer obligations |
| `orbyn-core` (`crew::reality::complexity`) | `8/8` pass | Helper-inclusive decision-point delta + cancellation-shortcut rejection |
| `orbyn-core` (`crew::time_machine`) | `8/8` pass | Bounded disposable checkout replay + read-only conflict dependency trace |
| `orbyn-core` (`crew::briefing`) | `32/32` pass | Deterministic return briefing ledger and routine chains |
| `orbyn-core` (`crew::tests::background::listeners`) | `19/19` pass | Background listener & `Continuous` revalidation triggers |
| `orbynd --bin orbynd crew` | `237/237` pass | Crew HTTP routes, Person authorization, local-only enforcement |
| Rust static & hygiene gates | Exit `0` | `clippy -D warnings`, `cargo fmt`, `check_rust_arch.py`, `structure_audit.py`, `check_ci_and_test_hygiene.py` |
| `engine-host` (`npm test`) | `543/543` pass | Engine host adapters and protocol tests |
| `web` (`npm run check`, `npm run build`, Vitest) | Pass · `913ms` · `1,266/1,266` files (`14,063/14,063` tests) | `tsc`, `eslint`, `arch-check`, `assert-no-mock` / `assert-no-previews` / `assert-no-inlined-fonts`, 6 embedded panels & `engineeringFuturesApi.ts` |
| `orbyn-designs` (`#1172`) | `23/23` catalog SHA-256 identical · `10/10` preview/server tests · `0` Chrome issues | 29 embedded frames; 793 text rects checked across Light (`minContrast: 4.51`), Dark (`5.29`), Dim (`6.07`) |

#### Platform & merge limitations

- **CI pending on Linux & Windows:** Linux and Windows CI matrix builds (`ci.yml`) and Tauri desktop packaging have **not** run locally (macOS host only); full cross-platform CI runs are required on GitHub Actions when PRs are marked Ready and merged to `main`.
- **Desktop recovery binaries unverified:** `FutureStateBinaryCompatibility` remains explicitly `StoreFixturesOnlyUnverified` until packaged historical desktop binaries are supplied.
- **Unrelated ambient failure:** Pre-existing `orbynd --test crew` test `crew_live_delegation::models_effort::crew_probe_proposes_real_model_ids_and_resolves_unique_display_label` fails on ambient codex probe (unrelated to `#6018`–`#6085`).
