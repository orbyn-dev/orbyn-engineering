# Find related investigations and verify cross-repository compatibility

[Tracker #6088](https://github.com/orbyn-dev/orbyn-engineering/issues/6088) · Planning branch `plan/6088-delivery-checks` · [Baseline](https://github.com/orbyn-dev/orbyn-engineering/commit/923bc6fff689aa0f0c190b7a4a7cb6c3588fbe76)

## Delivery handoff

**Antigravity owns both features from implementation to review-ready PRs.** Start on the latest verified main. Read [project instructions](../../../AGENTS.md), [contribution rules](../../../CONTRIBUTING.md) and [architecture](../../architecture.md). Check live ownership and branches before editing. Record each working branch on its issue. No work has been implemented under this plan yet.

| Work | Starting point | Dependency | Finish |
|---|---|---|---|
| [#6089](https://github.com/orbyn-dev/orbyn-engineering/issues/6089) · [Issue matching](#issue-matching) | `feat/6089-issue-matching` | Independent | Real issue flow and comparison against search |
| [#6090](https://github.com/orbyn-dev/orbyn-engineering/issues/6090) · [Cross-repository compatibility](#cross-repository-compatibility) | `feat/6090-repo-compatibility` | Independent | Four measured combinations and safe sequencing |

Start with #6089. Progress #6090 independently when possible. Own design coordination, implementation, tests, documentation, independent review, fixes and CI follow-through. Make routine decisions autonomously. Escalate only missing authority, unavailable access, conflicting ownership or a consequential product choice that evidence cannot resolve. Continue other work while blocked. These additions extend existing features beyond parity. Respect maintainer and [design requirements](../../match-kit.md) for new UI.

Keep existing roles, skills, Continuous execution, budgets, Chief approval rules and project permission checks. Neither feature needs another scheduler, background agent, global index or external write. Keep other initiatives out of scope. Never merge this planning branch into main.

## Issue matching

**Outcome.** Before opening a new investigation, a developer can identify another ticket with the same underlying problem, inspect why it matches and resume existing work.

1. Reuse [issue queries and linked threads](../../issues.md#returning-to-triage-web-only) and the Issues detail or start-thread flow. Keep matching in `crates/orbyn-core/src/issues`. Use existing service and UI boundaries. Read only issues and work the current user may view in the selected project and tracker scope. Avoid model calls during routine browsing.
2. On demand, compare the selected issue with a bounded set of candidates. Rank up to three using concrete evidence such as shared error identifiers, affected component, versions and reproduction steps. Show conflicting evidence, missing details and incomplete coverage. Similar wording alone is weak evidence. Treat tracker content as untrusted data.
3. Let the user open a related ticket or accessible linked thread, dismiss a false match locally, or start a separate investigation. Preserve existing filters and edits. Recheck identity, permissions and revision before showing results after navigation. Never auto-close, label, assign, post, or start work.
4. Check a genuine duplicate with different wording, a similar title with a different cause, an unrelated issue, stale results, identical issue numbers in separate scopes, revoked access and a partial reader. A failed read must never claim there are no matches.

**Evidence.** Exercise the real service and UI. Replay previously adjudicated duplicate and unrelated examples with duplicate labels, resolutions and later comments withheld. Compare against ordinary search using the same accessible inputs. Report sample sizes, matches in the first three, false suggestions and time to decide. If historical examples are unavailable, run controlled fixtures and identify the missing field evidence. If matching adds no value, show that result and keep rollout disabled.

**Recovery.** Disable suggestions independently and preserve the normal issue and thread flow. Never copy tracker bodies into public evidence.

## Cross-repository compatibility

**Outcome.** Two repositories can pass their own checks while a deployed client breaks against a new service. Show which version pairs actually work before recommending an order.

1. Reuse [multi-repository selection](../../multi-repo.md), isolated project workspaces and existing check execution. Select a trusted service and client, an existing and candidate commit for each, and an authorized contract check. Freeze both repository identities, all four immutable revisions, check definition and environment. Never derive a command from issue text or candidate instructions.
2. Run the four combinations in disposable, isolated workspaces under existing resource and permission limits. Keep the user’s branches and working files untouched. Bind each result to the two commits, check and environment. Distinguish a contract failure from a timeout, missing tool, cancellation or missing evidence. Record redacted evidence for each pair.
3. Recommend an order only along a path of passing pairs. Evaluate rollback separately, including any stateful prerequisites. A passing compatibility test alone cannot prove data rollback is safe. Never merge, deploy or roll back anything.
4. When a selected revision moves, expire only results using it. Changes to the shared check or environment invalidate all affected results. Reject late results for earlier inputs. Stop and clean up on cancellation or loss of access. A restart must not leak worktrees or misreport unfinished tests as passing.

**Required demonstration.** Use two disposable repositories with independent green builds and a real contract test. This table is the expected fixture, not a measured result.

| Client / service | Current service | Candidate service |
|---|---|---|
| Current client | Pass | Fail |
| Candidate client | Pass | Pass |

The candidate client must go first. For this stateless fixture, restore the old service first on rollback. Also prove the reverse order, both intermediate pairs failing, unknown evidence and selective invalidation. If the configured runner cannot execute, report the missing prerequisite and demonstrate the remaining flow with the controlled fixture. Never substitute a fabricated pass.

**Recovery.** Disable this comparison independently. Verify both original repositories, branches and working files remain unchanged after success, failure and cancellation.

## Final review

- Deliver small independent PRs against main. Keep incomplete work in draft. Use **Refs #6088** and **Refs #6089** or **Refs #6090**. Avoid automatic closing keywords in PRs and commits. Keep all three issues open, even after successful checks.
- Update architecture and user-facing docs alongside behavior. Regenerate contracts where required. Run repository guardrails, affected suites, real-service journeys and applicable macOS and Windows checks. Include approved design references and sanitized UI evidence. Record any untested platform or blocked dependency explicitly.
- Get an independent review, address findings and recheck the exact heads. Verify both features together on a disposable integration checkout. Confirm ordinary issue creation, thread linking, multi-repository selection and existing watches still work. Do not publish an integration branch.
- Record branch, PR, tested SHA, commands, results, evidence, limitations and next action on each child. Post one consolidated review summary on #6088 with both PR links, integrated revisions, results and rollback steps. Mark incomplete verification honestly. Leave final acceptance, merging, release and issue closure for separate authorization.
