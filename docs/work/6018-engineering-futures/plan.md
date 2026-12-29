# Five engineering experiments for Crew

[Parent tracker #6018](https://github.com/orbyn-dev/orbyn-engineering/issues/6018) · Proposed for review · [Baseline 5673911aaf](https://github.com/orbyn-dev/orbyn-engineering/tree/5673911aafdefa3cadeeaae9f7ead944b6e7e574)

Can a fix teach us where the next failure will occur? Can a maintainer remove an old design choice without losing behavior that later work depends on? Each experiment asks for a reproducible example that would change an engineer’s decision. All thresholds below are proposals. No pilot has run.

**First decision.** Approve or revise the Bug Immunity pilot and nominate a maintainer to select the held-out cases. Run the simulator independently if a second owner is available. The other three experiments can use their own fixtures. Priority expresses research value, with no dependency between initial pilots.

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

## Review and delivery

1. **Before building**, obtain maintainer agreement for each addition beyond [parity](../../parity.md). Record the owner, revision, baseline, run budget and stop condition in its issue. Use existing fixtures and reports first. A shared framework can wait until two pilots demonstrate the same need.
2. **For an approved pilot**, branch separately from main. Use synthetic local inputs, disposable storage and bounded execution. Exclude credentials, live services and user worktrees. On cancellation, stop workers, retain sanitized evidence and discard only experiment-owned state. Record missing runners as blocked.
3. **Before integration**, replay a transferred late-write scenario across a simulated upgrade. Verify the same failure boundary and confirm that changing the revision invalidates the earlier result. Record macOS and Windows evidence separately. Document Linux service coverage where relevant.
4. **At review**, link the exact revisions, reproduction steps, controls, failures and remaining uncertainty from each issue. Record proceed, revise or stop with a reason. Route approved visible changes through Product UI/UX Design, then schedule a separate usability and accessibility pass. Keep this planning branch out of production.
