# Autonomous maintenance in Crew

Use a project policy to let Crew check changes as they happen. Start with **Observe** to see which checks can run. Enabling a workflow makes it eligible for work. Each run still needs the right evidence, permissions and budget.

## Enable all six workflows

1. On the local device, open a trusted project with Crew Preview enabled. In **Crew → Activity**, open **Feature health**. Under **Continuous Feature Maintenance**, expand **Autonomous maintenance**.
2. Choose a mode. Under **Allowed workflows**, select **Counterexamples**, **Bug immunity**, **Future state simulator**, **Intent debugger**, **Complexity reduction** and **Time machine**. A new policy starts off with only Counterexamples selected.
3. Set positive values for time in seconds, cost in cents and maximum concurrency. Enter comma-separated project-relative paths under **Allowed paths**. Avoid absolute paths and `..`. For quiet hours, set both hours in UTC, from 0 to 23, with different start and end values.
4. For a pinned scenario runner, enter its trusted digest in **Approved runner digest**. The field cannot install a runner. Check the prerequisites below before authorizing repairs.
5. Choose **Save policy**. For Continuous, set a positive interval in seconds and choose **Confirm continuous mode**. Scheduled work can incur charges. Leave the service running for background checks.

| Mode | What Crew can do |
| --- | --- |
| Off | Disable background maintenance for the project. |
| Observe | Discover eligible work and run permitted checks without editing the project. |
| Autonomous | Respond to eligible events and allow bounded, isolated repairs where supported. |
| Continuous | Add scheduled rechecks to Autonomous. Duplicate ticks in the same interval are grouped. |

## What starts a check

| Workflow | Trigger and evidence |
| --- | --- |
| [Counterexamples](counterexamples.md) | A supported correction can produce a provisional scenario. Its fixture, operations and digest must pass validation and the runner must be available. A scheduled check needs an eligible scenario. A provisional result cannot make a permanent rule. |
| Bug immunity | A confirmed fix can test an ownership rule against a supported component. Crew needs a proposed or active rule, a matching target and a configured evaluator. A failure report alone cannot supply a rule. |
| Future state simulator | A reported change to storage, SQL, migrations or schema triggers a disposable schema rehearsal. Check the version range and crash recovery result. This covers the rehearsal’s data and operations only. |
| Intent debugger | A dependency change, design change or decision evidence update can prompt a review. Crew needs an active decision it can identify. A person decides whether to amend it. |
| Complexity reduction | A feature completion or revalidation can prompt comparison. In a Git project, bind the feature to a Reality run using `reality:<run-id>` in its checks. The run needs at least two candidates and must remain uncancelled. A recommendation needs human adoption. |
| Time machine | A reproducible regression can trigger a bounded Git replay. The target commit needs a parent. A clean replay still needs behavioral verification. Conflicts, timeouts and missing verification can prevent a verdict. |

Crew acts on recorded events. Selecting a workflow does not create missing scenarios, decisions, comparison candidates or verification tools.

### Time machine permissions

The panel preserves the policy’s tool and role lists. It has no editor for these lists. For automatic behavioral verification, a local person must authorize exactly one of the following entries in `allowedTools` through the project policy API (`PUT /api/crew/projects/{id}/maintenance/policy`). Preserve the rest of the policy when saving.

- `time_machine_node_test` selects Node tests.
- `time_machine_cargo_check_and_test` selects Cargo check and tests.

These profiles apply in Autonomous and Continuous. Both grants together, neither grant, or generic tools such as `cargo_test` and `vitest` leave verification unselected. Only authorize execution for trusted code.

### Counterexamples repairs

Scheduled checks of active scenarios record findings only. An eligible provisional repair needs a writer with an isolated Git worktree and a different, enabled, read-only Reviewer in the project roster. The writer must commit the change and leave its checkout clean. The Reviewer checks that commit and returns a scenario verdict. A failed task, a blocked verdict or a cancelled job cannot verify the repair. Passing these checks leaves Team review and merge approval separate.

Configure a trusted runner that advertises `supportsVariants` and supplies a clean, stamped build of that commit in slot A. The bundled browser runner reads a preconfigured variant map. Your build pipeline must supply the matching candidate. Crew checks the original scenario and an unseen timing variation against the same build. Missing or mismatched evidence goes to **Needs You**.

## Read the result and stop work

Check **Autonomous outcomes** for recent summaries, revisions, spend and status. A completed investigation can report a failure. Read the underlying result before relying on the **Verified** count. Feature restoration requires passing evidence for all bound checks on the relevant revision. Repairs are limited to two attempts per feature and revision and require independent review. Maintenance grants no authority to merge or publish code.

- **Deferred** can mean quiet hours or capacity limits. **Blocked** can mean stale evidence, unavailable tools or missing inputs. Resolve the stated cause before relying on a later check.
- **Needs You** groups related exceptions. Open **Repeat receipts** to compare job details. Dismissing a notice leaves the cause unchanged.
- **Pause maintenance** stops new dispatch and marks queued, running and deferred jobs cancelled. A worker already running may take time to stop. **Resume maintenance** allows eligible work again. Individual feature watchers have separate controls.
- **Pause & Revoke** followed by **Confirm revoke** withdraws authorization. Review and save a new policy to clear revocation. If the policy is still paused, choose **Resume maintenance**.
- If **Paused — prior effect uncertain after restart** appears, inspect the job, revision and actual effect before choosing **Confirm effect & resume**. If you cannot establish what happened, choose **Discard & revoke**. Revocation cannot undo a prior effect.
