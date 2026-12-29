# Review stages

Slice 4b of [docs/crew.md](../../../../../docs/crew.md#review-stages), behind `CoreConfig::crew_preview`. A review lane is a run of
its own. Code, not a model, decides whether a finding is true.

| Module | Owns |
| --- | --- |
| `lanes` | `crew_review`: one read-only run per lane, no cap, also after the work has passed. A lane named again is its next round. A call is paced by the MCP timer's own deadline (room for the longest start seen plus a reserve; the first lane always starts), and a call it cuts short is an error listing the lanes started, waiting on a person, refused and not reached. The lanes the repo's rules ask for are added on every call, so asking again re-runs them. The reviewer's prompt and its key |
| `findings` | `crew_finding`: a reviewer files a typed finding; the core stamps author, lane, commit, run and id |
| `decide` | `crew_check_finding`: the finding check, the Evidence it cites and the `finding_check` Gate |
| `fix` | The fix brief for a confirmed finding, and the loop stop |
| `ended` | What follows a task that passed: a second run decides, a fix re-runs the lanes, a lane tells the lead |
| `status` | `crew_review_status`: lanes, rounds, each finding's check and standing, and what each run spent (`cost`). Derived, never stored |
| `rules` | The `lanes` of `.orbyn/crew.json`: a repo rule can only add a lane |
| `controls` | Person-owned once consent and unlocked required-lane waivers; exact launch admission |
| `control_view` | Read-only eligibility and receipts view for review controls (`CrewReviewControlView`) |
| `gates` | Fresh per-lane workflow Gates and lifecycle snapshots; no model pass/fail verdict |
| `publication` | Lead-requested advisory PR comment export (`crew_publish_review`), independent of reviewer completion and merge authority |

## How it works

- **Lanes.** The lead names lanes (any lowercase word); repo rules add more, read from `.orbyn/crew.json` **at the commit the work
  started from**, so a worker cannot edit a lane away; a broken file is an error. Each lane is a task with a `review` brief, routed by role
  `review` and its lane at the worker tier (lead tier for the `security` lane, a locked lane, the merge-owed `correctness` lane and a lane only the builder's vendor can review), to another vendor than the builder where one is configured. It has no write lease and posts
  only to the lead. It is told the work's purpose, the commit and how many checks passed (the task's own, not a finding check's), never a check,
  its command or the builder's transcript.
- **Read-only is checked by bytes.** Every file already changed when the review begins (the work under review, in the usual case)
  is a protected path of the reviewer's key, so the core's snapshot compares it, and a scope check fails any other changed file
  (a `diff_size` of 0 when nothing was changed). More than 256 changed files is refused: commit the work first. A run that fails the check
  stops, and its findings cannot be confirmed. A lane runs at most 5 rounds on one piece of work.
- **Git checks.** `git update-index --assume-unchanged` or `--skip-worktree` hides an edit from Git. Admission refuses either flag, including flags
  already present in a sparse checkout; verification fails if either appears. The cost is one `git ls-files` at admission and per verification,
  with no file reads. Scope and size checks retain `--exclude-standard` and disable the untracked cache.
  Pre-existing ignored caches do not require broader scope or data removal; ignored new files remain invisible to these checks.
  No generic cache names are specially exempted, and the core does not widen leases or remove existing data.
  `git_hardened` disables repository filters and diff converters, tree/global/system attributes and replace refs. The scope, size and changed-path checks use `git_byte_exact`, which also disables line-ending conversion and the untracked cache; the capacity and flow reads use it for byte-exact diffs too. Those checks need Git 2.40 or later, where `GIT_ATTR_SOURCE` keeps a checkout's own `.gitattributes` out of the read; older Git errors them rather than pass bytes it did not compare.
  Git's `info/attributes` overrides are a separate source: scope and size checks refuse a nonempty, unreadable or nonregular override file
  with an error; an absent or empty readable file is accepted. The preflight checks metadata without reading attribute contents.
  If git cannot list the index, or the flags were recorded for another directory than the one checked, nothing passes: the task goes to a person (a task whose index cannot be listed does not start).
- **Findings** are the protocol's object. A finding has no state: it blocks nothing until a Gate at `finding_check` confirms it.
  `crew_finding` is a member tool, so it refuses once the reviewer's run has ended (H7); the Gate is a core write and does not.
- **The check.** With a `repro` (a check the lead states as the *correct* behaviour, run for at most 2 minutes), the core runs it: failing confirms
  the finding, passing leaves it unconfirmed, a repro that cannot run decides nothing. Without one, an independent second review of the lane
  runs on **another vendor than the first reviewer**: if none is configured it is refused, with the reason stored, never run on the same vendor.
  It is never shown the finding and confirms only if it reports the same file within 3 lines, and not if it filed more than 3 findings in that file
  (it files at most 10). Both write core Evidence and a Gate decided by `code` (naming the engines on each side), stored with the reviewed task and kept
  out of the task's own verification Evidence. One Gate per finding, written in one transaction. A model's review is never a pass or fail gate.
- **The fix loop.** A confirmed finding sends a fix brief to a builder, written by the core and started through the same function as
  `crew_start`. It is refused for a file the reviewed task could not write, a file outside the task's own `file_scope` checks,
  a test or CI file, a protected path or a file that is not there.
  Its key is the reviewed task's checks, the repro, a check that the file now differs from the byte digest in the core's immutable key (a cheap guard that it was touched), and a scope
  check (the files changed when the fix began, and the finding's file). The files already changed (the work under review), bar the finding's file, are held by
  their bytes, as a reviewer's are. A fix that changes nothing fails and stops. The lanes run again when a fix passes, after the last fix still running.
- **When a finding stops blocking.** A place (lane and file) with a confirmed finding blocks until a fix that names it has passed **and** a repro has proved it:
  the lead's repro, which was in the fix's key, or one the lead supplies after the fix (`crew_check_finding` with a `repro` on a finding the core confirmed by
  agreement), which must pass now and is then recorded as Evidence and a `checks` Gate on the finding. A finding confirmed by agreement has no repro, so a fix
  alone never clears it: a cosmetic edit, a changed copy or a silent re-review change nothing. It blocks again if a later finished round reports the place.
  Nothing else clears it yet: that is a person's act (see #450). A reviewer that goes quiet, or rewords its claim, clears nothing (`unreported`).
- **The loop guard.** The fix task has slice 3's guard. A lane and file gets one fix brief, so a reworded claim is the same place, and one reviewed
  task gets at most 3 fix briefs. Past either the loop stops, the lead is told, and a person decides.

## Limits of Preview

The #450 source changes add review-control and lane-Gate contracts, register migration 46 after the forge migration 45,
and connect launch and merge admission. Focused fake-engine, store and HTTP tests cover these paths; real-engine qualification is not claimed.

- A fingerprint (lane, file, claim) only labels a finding across rounds; the guard and the blocking keep to the lane and file.
- Accepted remaining Git limits (#451): a new file hidden by `.gitignore`, `.git/info/exclude` or `core.excludesFile`;
  a crafted `.git/index` whose saved file times match an edited file; a `.git` file pointing to another git folder;
  a Git older than 2.40, where the byte-exact checks error instead of passing; and in general a writable `.git` in the checkout. A write outside the checkout is seen by none of the checks. The `info/attributes`
  preflight can race a metadata change. Refusing flags and disabling conversions do not establish filesystem isolation or immutable Git metadata.
  Counting all ignored files would charge pre-existing caches and local data to a narrow task; this slice preserves compatibility instead.
  Task-start byte baselines and stronger output/read bounds are future work, alongside #436 isolation. Git output remains buffered;
  diff-size's existing 2 MiB per-untracked-file ceiling is not an aggregate work bound. The ignored-path gap is not closed here.
- The touched-file guard uses the core's byte reader, with no shell command, Git attributes or mutable copy in `.git`.
  Spaces and the existing path grammar's `@` and `+` need no shell quoting. Unicode and shell metacharacters remain refused by the wire path grammar;
  this change does not widen that contract. A missing, unreadable or nonregular file cannot pass the guard.
  Old in-flight fix keys containing the shell guard are refused on verification; restart those fixes under a new authorized task.
- A fix is refused for a file that changes what checks run (`package.json`, `Makefile`, `justfile`, `conftest.py`, `pytest.ini`, `setup.cfg`, `Cargo.toml`, `jest.config.*`, `vitest.config.*`, `.cargo/config.toml`, ...) and for any file a check command of the reviewed task's key names.
- The lead's clearing repro is the lead's responsibility: it must pass now and is not shown to have failed before the fix (the Gate says so). Every attempt, a failing one too, is recorded. Exact-commit repro and fail-before/pass-after evidence remain work for #451 with isolation/process ownership in #436.
- A repro runs in the checkout as it is now, not at the finding's commit (its Evidence records the commit it ran on).
- Reviewers share the lead's checkout. The lease rule, the protected-file comparison and the scope check keep them read-only; no sandbox does (#436).
- A rule's `when.paths` are file or `dir/**` patterns, like a lease; `required` and `checks` in the rule file are not read here yet.
  Locked lanes cannot be removed. A local-person endpoint records a reasoned waiver for another required lane; it never clears findings.
- The approved consent/badge UI is integrated on the live stage list. The required-lane removal dialog, the board `CardMenu` lane actions (`web/src/features/crew/board/CardMenu.tsx`), and the engine-tier Settings editor
  have mock-backed Chromium interaction and Light, Dark and Dim visual checks, including narrow layouts.
  Person-owned reviewer lane write routes (migration 114 `crew_added_lanes.sql`: `POST /api/crew/flow/tasks/{id}/lanes`, `POST /api/crew/flow/tasks/{id}/lanes/cancel`, `POST /api/crew/review/{task_id}/remove-lane`) let a person add, cancel or remove lanes directly.
  PR advisory-comment delivery uses a lead-only Network action covered by fake-protocol and recovery tests.
  The read-only task locator is installation-local, not a publicly accessible report or publication grant; forge clickability is unqualified.
  ACP engine-tier Settings have a separate core map, explicit default-model pins and person-only CAS API.
  Existing native `CoreConfig::crew_tiers` family/model words keep their contract.
  Real-engine behavior, native URI delivery and real forge publication remain unqualified.

## Review controls and lane Gates

Same-vendor fallback asks the person for once consent for a particular subject, lane, commit, round, engine and model.
It expires after ten minutes; Wait authorizes nothing. The actual start consumes it atomically and rechecks the head.
The Full-mode Security exception is a separate lead-tier run with the "Same engine as author" badge and High risk;
On and Off ask. Finding checks remain cross-vendor. The badge comes from the stored route of a launched reviewer.

`review_lane_gate(subject, lane, expected_commit)` derives a protocol Gate at stage `review` with `lane`, from the
latest round's read-only Evidence and unresolved findings. No Evidence means no Gate; unchecked/pending findings,
a failed/incomplete run or another commit cannot pass. Global `blocked` remains confirmed-only. Lifecycle writes
append snapshots; status reads never write and consumers must derive fresh state for their expected head. The Gate
records workflow completion, not proof of code correctness. A required-lane waiver never counts as a passing review.

## Decisions for #451

| Original criterion | Decision and remaining evidence |
| --- | --- |
| Reworded claims and fingerprints | Accepted: fingerprints label reports; blocking and the loop guard retain lane + file. A paraphrase or silent lane cannot clear a confirmed finding. Exact semantic claim identity is not implemented. |
| Reviewer checkout at the commit | Deferred to #436: shared-checkout lease and byte checks provide no process or filesystem isolation. |
| Second blind lane cost | Accepted whole-lane, cross-vendor blind confirmation. Anchoring it on the claim changes the independence rule. The cost is read, not guessed: each lane run's result stores what it spent (`CrewResult.usage`: turns, minutes, and the tokens the engine reported, written by `settle` from the run's worker thread), and `crew_review_status` reports that per round and totals the second blind lane's own runs under `cost`. No number is recorded here yet: only a real run spends real tokens, and `tokens_reported` says whether an engine told one. |
| Fix outside original scope | Changed: a confirmed finding outside the reviewed task's own `file_scope` checks now gets no fix brief, and the lead is told a person must authorise a new task; the fix still inherits the original checks. The residual is accepted: no automatic scope expansion, and check-defining manifests remain refused. Test: `a_fix_outside_the_tasks_scope_checks_is_refused`. |
| Real Claude and Codex yield | Unqualified: only fake engines are tested here. Real provider runs and confirmed-finding yield remain outstanding. |
| Hidden paths and index flags | Partially changed: all hiding flags refuse admission/fail checks; sparse checkouts with skip-worktree entries are intentionally unsupported. Ignored new files remain an accepted blind spot to preserve ordinary cached checkouts. Crafted index stat data remains a limit above; #436 isolation is still needed. |
| Clearing repro at finding commit | Deferred: current-checkout repro is recorded as such; fail-before/pass-after at exact commits and isolated process lifetime remain outstanding with #436. |
| Byte-exact Git | Closed, and settled as scoped: only Crew scope, size and changed-path checks run `git_byte_exact` (autocrlf, safecrlf and untracked cache off), and they need Git 2.40 or later for `GIT_ATTR_SOURCE` (older Git fails them closed). `git_hardened` keeps the checkout's line-ending conversion on purpose: the reads it serves compare a working tree against its index, so forcing the conversion off publishes a clean `core.autocrlf=true` checkout as changed (measured on Git for Windows 2.43, where `status --porcelain` reads ` M f.txt` for a file whose bytes the conversion left equal, and the index rebuilt without stat info so Git compares content). Every other hardened caller is either a working-tree comparison, where the conversion has to stay on, or a read of stored objects and metadata, where it changes nothing: `show commit:path` and `cat-file` return the blob's own bytes under either setting, and `rev-parse`/`ls-files`/`ls-tree` answer without reading file content. Repository metadata remains writable. Test: `hardened_reads_keep_the_checkouts_line_ending_conversion`. |
| Touched guard and plain HEAD reads | Changed: core digest comparison and hardened HEAD reads in `review/lanes` and the start path's `classes/file`. No generic shell rewriting. |

#451 closes with these decisions: each limit is changed, accepted with the limit stated above, or deferred. The deferred work is tracked where it will be done, not here: a reviewer's own checkout and the exact-commit clearing repro are #436, and the real Claude and Codex yield and the second blind lane's cost are #1864. This is partial hardening, not full qualification of the review stages.

## Measuring review yield and second-lane cost (#1864)

For a known defect, record the reviewed commit, lane, round and actual engine route. Use the
matching passed primary round in `crew_review_status`. Count its filed findings once by ID.
Report the count whose `own_check` is `confirmed` over the number filed, and list
`unconfirmed`, `pending` and `unchecked` separately. Keep the result provisional while checks
are outstanding. With no filings there is no ratio. Record whether the known defect was found
separately. A later dismissal does not change the original check.

Use `own_check` because `check` can inherit an earlier confirmation in the same lane and file.
That inheritance keeps a reworded finding blocking without counting a second confirmation.
Independent second reviews supply evidence for the original findings and do not add to the denominator.

For a single review round, match `second_reviews[].finding` to its filed IDs and record each
matching task's turns, minutes and input and output tokens. The `cost.second_lane` totals cover
**all** included rounds on the subject. Only aggregates include `reported_runs`. Zero runs means
no observation. Compare each field’s reported run count with `runs` before quoting a total.
A smaller count means the sum is partial. A reported zero counts,
and a missing value does not. `tokens_reported` only indicates that at least one token count
was present. Stored field coverage alone cannot establish live provider spend.

## Tested

The focused `review_publication` and forge `crew_review_tests` regressions pass with private fake engines and forge protocols. Publication
requires a completed clean-baseline lane at the PR's exact base/head, real live lead binding, same-repository identity,
and ordinary Network gate admission. Blocking findings may be included; comments never approve a PR or change Gates.
Intent/body/admission are immutable and audited; an uncertain send only reconciles and never automatically retries.
Publication-only transaction fences reject persisted Stop before claim and Sending, even while a run is nonterminal.
Explicit renewal creates a linked fresh intent/admission only for a provably pre-send stale/expired record; possible effects
retain their scope fence. Closed/merged PRs may still yield an exact receipt during read-only reconciliation, never a new send.
Focused repair regressions cover Stop at both transaction boundaries, pre-send renewal and closed-PR receipt recovery.

`tests/review.rs` runs fake engines: an unconfirmed finding blocks nothing, a confirmed one sends a fix brief and the re-review shows it fixed, the
same finding twice stops the loop, a lane added after a pass runs, a review call cut by the tool budget names its lanes (paced by the real timer), repo rules add lanes, a second review confirms by agreement or leaves a finding unconfirmed, a
reviewer reads and reports, and the second blind lane's cost reads back from its own stored result. `tests/review_rules.rs` covers the pure rules.
