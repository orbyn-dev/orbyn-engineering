# Autonomous maintenance and five engineering experiments for Crew

[Parent tracker #6018](https://github.com/orbyn-dev/orbyn-engineering/issues/6018) · Proposed for review · [Baseline 5673911aaf](https://github.com/orbyn-dev/orbyn-engineering/tree/5673911aafdefa3cadeeaae9f7ead944b6e7e574)

Can a fix teach us where the next failure will occur? Can a maintainer remove an old design choice without losing behavior that later work depends on? Each experiment asks for a reproducible example that would change an engineer’s decision. All thresholds below are proposals. No pilot has run.

**First decision.** Review the project policy and the Counterexamples pilot below. Each experiment can develop its fixtures independently. Automatic operation depends on the policy and job lifecycle in #6038. No experiment depends on another experiment shipping first.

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

## Delivery & Pilot Evidence

### Delivery map (19 Draft PRs, human-reviewed before merge)

All 19 implementation PRs remain in Draft awaiting human review and sequential merge to `main` (zero merges or deploys without human authorization).

| Initiative | Engine | Store / Runtime / Contracts & Routes | Head SHA / Notes |
| --- | --- | --- | --- |
| `#6038` Maintenance (P0) | `#6039` → PR #6046 (`12a4b69ba9`) | `#6040` → PR #6047 (`2e79f2104d`, Migration 171 + store/contracts) → PR #6063 (`2871237663`) | Runtime, Person routes, 10-step unattended pilot + 9 adversarial controls |
| `#6019` Bug Immunity (P0) | `#6027` → PR #6043 (`a628e634e4`) | `#6028` → PR #6050 (`029e09ed37`) → PR #6059 (`9a04b5a49c`) | Real voice `09b225ae81` → billing `d378272dd3` & permissions `abcfa5eac3` benchmark (Node v26.13.1); contracts, lifecycle routes, fix trigger |
| `#6020` Future State Simulator (P0) | `#6029` → PR #6041 (`66b70de57f`) | `#6030` → PR #6051 (`4877c98bfd`) → PR #6058 (`a15668dc0c`) | Disposable SQLite `Store::open` rehearsal; contracts, rehearsal route, migration trigger |
| `#6021` Intent Debugger (P1) | `#6031` → PR #6044 (`dde8bfa349`) | `#6032` → PR #6048 (`6308bd6e66`) → PR #6061 (`68f1198d92`) | Live `CrewDecision` + `CrewFeatureHealth` analysis; contracts, read-only route, trigger |
| `#6022` Complexity Reduction (P1) | `#6033` → PR #6045 (`e289693669`) | `#6034` → PR #6049 (`2bdfe7e18c`) → PR #6056 (`1462819cab`) | Read-only Git `CrewRealityRun` evaluation; contracts, route, trigger |
| `#6023` Engineering Time Machine (Research) | `#6035` → PR #6042 (`80c71eec5f`) | `#6036` → PR #6053 (`3d8be852b6`) → PR #6057 (`6dacc500e0`) | Disposable Git checkout replay; contracts, route, regression trigger |
| `#6037` Cross-Feature Integration | — | PR #6070 (`ae5467d959` on 6-stack base `0f9455b7bf`) | Unified 6-workflow bridge, `Observe`/`Autonomous`/`Continuous`, Bug Immunity → Future State upgrade replay + revision invalidation, Intent Debugger → Time Machine read-only trace, Complexity → Reality, adversarial controls, non-visual Web API client (`web/src/features/crew/nextgen/api/engineeringFuturesApi.ts`) + Vitest |
| Design Handoff | — | [`design-briefs.md`](./design-briefs.md) (`541315de75`) | 6 embedded Crew surfaces, zero standalone dashboards, zero frame-ID collisions |

### Measured pilot outcomes & verification status

Status on combined `#6037` tree (`ae5467d959`): **macOS locally verified & experimentally validated**; **Windows, Linux CI, desktop recovery binaries, and visual UI frames remain unverified / pending**.

| Suite / Gate | Observed Result | Scope covered |
| --- | --- | --- |
| `orbyn-crew` | 300/300 pass | Core workflow engines and guards |
| `orbyn-store crew_maintenance` | 5/5 pass | Migration 171 + maintenance store persistence |
| `crew::maintenance` | 19/19 pass | 10-step pilot + 9 adversarial controls + 6-workflow unattended run |
| `crew::counterexamples::immunity` | 7/7 pass | Voice → billing/permissions transfer reproduced twice on broken parents, clean on fixes, valid current-owner replies pass |
| `crew::futures` | 21/21 pass | Disposable upgrade/downgrade rehearsal and revision invalidation |
| `crew::decisions::intent_debugger` | 4/4 pass | Premise classification, missing-citation `Unknown`, consumer obligations |
| `crew::reality::complexity` | 5/5 pass | Decision-point delta (incl. extracted helpers) + cancellation-shortcut rejection |
| `crew::time_machine` | 4/4 pass | Bounded disposable checkout replay + read-only conflict trace |
| `crew::briefing` | 32/32 pass | Return briefing ledger and routine chains |
| `orbynd routes::tests` / `service_routes` | 6/6 / 97/97 pass | Local read / Person write route enforcement |
| `web` (`npm run check` + Vitest) | Pass + 32/32 pass | Generated contracts + `engineeringFuturesApi.ts` |
| Architecture & structure checks | Exit 0 | `check_rust_arch.py`, `structure_audit.py`, `node web/scripts/arch-check.mjs` |

### Architecture decisions, known limitations & remaining risks

- **Owner reuse:** Built directly on existing Crew, Counterexamples, Futures, Decisions, Reality, and Return Briefing owners without introducing a competing orchestration framework.
- **Storage isolation:** Uses a single SQLite migration (`171_crew_autonomous_maintenance.sql`); Bug Immunity stores state in project preferences JSON with atomic delta accumulation to avoid migration collisions.
- **Platform & binary coverage:** Windows and Linux CI have not run on the Draft PRs; desktop binary upgrade/downgrade recovery is unverified (store-fixture rehearsal only, per the `#6020` stop condition).
- **Runtime evaluator & UI gate:** Bug Immunity production evaluator binary plug-in is pending (`crew_immunity_evaluate` fails closed when unconfigured); visible UI panels are gated on `orbyn-designs` frame authoring ([`design-briefs.md`](./design-briefs.md)).
- **Merge readiness:** All 19 Draft PRs await human review and sequential landing onto `main`.
