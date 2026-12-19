# Counterexamples

Counterexamples is a Crew capability: executable engineering memory, bounded counterexample
discovery and playable engineering decisions. It lives inside the existing Crew conversation and
shared Crew state; it adds no dashboard, no separate navigation and no parallel permission model.

See the [workspace architecture](architecture.md#workspace) for the storage and trust boundaries.

## What it does

- Turns an explicit person correction or an accepted decision into a **structured, declarative
  scenario**. A scenario over a code-owned fixture, synthetic items, allowlisted steps and a rule.
- **Explores** a bounded set of schedules over a scenario, varying reply ordering and timing,
  cache state, selection order and return-to-original; it never runs an exhaustive space.
- **Observes** frames at animation-frame and DOM-mutation boundaries, not only the final state,
  and distinguishes a pass, a repeatable failure and an inconclusive observation.
- **Shrinks** a failure to the smallest reproducible sequence found within the budget and re-runs
  it from fresh state before calling it repeatable.
- **Persists** scenarios (versioned), runs and findings with revision, fixture, runner and schedule
  binding, so reopening the thread reproduces the same event order and a stale input cannot pass.
- **Routes repair**: one repair owner and a different independent verifier; repeated failed repair
  attempts stop and escalate to the person.
- **Presents decisions**: when two valid implementations differ observably, a paired replay and an
  accessible text explanation let the person choose one, accept both, defer or dismiss. Choosing
  fix 1 or fix 2 becomes a person-owned decision rule; defer, dismiss and accept both bind nothing.

## Layers

| Layer | Owns |
| --- | --- |
| `orbyn-contracts::crew::counterexamples` | Closed wire types for scenarios, runs, findings, comparisons, runner protocol (including the variant request) and the project view. Generated TS lives in `web/src/generated/`. |
| `orbyn-crew::counterexamples` | Pure, IO-free validation, bounded schedule generation, frame-rule judging, shrinking, four-version classification, relevant pair selection and decision-needed detection. No subprocess, no browser, no store. |
| `orbyn-store` (migration 132; Next-Gen is 128–131, Counterexamples 132–133, and the reconciled usage/selection stack 134–138) | `crew_counterexample_scenarios`, `crew_counterexample_runs`, `crew_counterexample_findings`, `crew_counterexample_comparisons`; one checked transition per transaction; run settlement, finding creation and finding events commit together, comparison settlement and its card event commit together, and a repair-task stop commits with the finding transition; startup marks lost running runs and comparisons inconclusive; bounded tables auto-prune terminal rows, expose audited DELETE routes and a person-owned retention sweep. |
| `orbyn-core::crew::counterexamples` | Scenario validation and digests, runner boundary and capability verification, run lifecycle, judging, shrink orchestration, findings, repair routing, planning context and draft/dispatch tools, four-version comparison orchestration and person answers. |
| `orbynd` routes | Transport only: `/api/crew/projects/{id}/counterexamples...`. Reads are Local; mutations are Person routes behind Crew Preview and the local-device gate. |
| Web | Native inline finding, replay and decision controls in the Crew/Chief conversation; no new dashboard. |

## Scenario contract

A scenario is a small declarative record. It is not code and cannot name a program, file path, URL,
selector, script, executable skill or model instruction:

- `fixture`: an allowlisted, code-owned fixture: `reviews.switch-identity.v1`,
  `issues.switch-identity.v1`, `inbox.draft-preservation.v1`,
  `chief.model-inheritance.v1` or the calibration fixture `reviews.switch-identity-fixture.v1`.
  Each fixture has a digest the runner must report.
- `items`: 2 to 4 synthetic items `{ key, label, title }`; keys are lower-case letters, digits, `-`
  or `_`; labels and titles are short display lines without control characters or secrets.
- `rule`: `identity` (the visible detail heading, visible body and enabled action targets must
  agree on every frame, and the selected row must match the shown detail outside a loading
  transition) or `completion` (the same frame checks, with the requested item visible at
  completion). A loading frame passes only when it shows no mismatched content: a blank panel, or
  the previous item clearly labelled with its own heading and no enabled actions. The P6 rules are
  `preservation` (with `inbox.draft-preservation.v1`: the visible detail must keep its draft body
  across the Inbox -> Chat round trip) and `inheritance` (with `chief.model-inheritance.v1`: the
  visible model and effort must both belong to the selected Chief default or explicit override).
  Both select one item and wait for it; a non-loading frame that lost the body or detail heading is
  a visible failure (`bodyMismatch` or `detailMismatch`), never merely `notCompleted`. A fixture
  only accepts its own domain rule.
- `steps`: 1 to 8 allowlisted steps: open the surface, select an item, wait for an item. The first
  step opens the surface. `identity` needs two different selections; `completion` needs a
  selection and a wait for that item; `preservation` and `inheritance` need one selection and a
  wait for that item.
- `cache`: `cold` or `warm`.
- `source`: where it came from: an explicit correction (a thread and the person's selected
  message in it), an accepted decision, or a manual person write.

Validation rejects hostile shapes: unknown fixtures, too many items or steps, unknown items,
control characters, secrets and credentials. A selector-looking title is harmless text; the runner
never interprets scenario text as an instruction.

Each scenario version has a canonical digest over format, fixture version and digest, title and
spec. A revision appends version `n + 1` and marks version `n` superseded in one transaction;
evidence binds the exact version and digest. A scenario names at most one source; a correction
must name a thread in the project and a person message that belongs to that thread. A manual write is
active at once; a correction-derived proposal is created as a draft and stays provisional until a
person accepts it. Scenarios become binding project policy only through the person-owned decision
route; a scenario never promotes itself.

## Runner contract

Execution is gated on an explicitly configured runner, never a default: `ORBYN_COUNTEREXAMPLES_RUNNER`
names a program (JSON `{program, args, cwd}` or a bare path). The program runs out of process with
a scrubbed environment and bounded time and output. No local Rust build fallback exists.
The runner runs in its own process tree (process group on Unix, job object on Windows), so timeout
or cancellation stops nested browser processes as well as the wrapper; the core owns and removes
the runner temp root on every exit path, including a wrapper killed on Windows, and the browser
runner tears down its nested Playwright group and removes its own temp folder on signal/timeout.

- Capability probe: `program args... --capabilities` prints a `RunnerCapabilities` JSON object
  (name, version, digest, fixtures with digests, max schedules, replay budget).
- One run: write one `RunnerRequest` JSON line to stdin, close stdin; read one `RunnerResponse`
  JSON object from stdout. The runner executes the given fixture and `RunnerSchedule`, observes
  the frames and returns samples, completion and duration; it never chooses steps or judges the rule.
- The core checks that the fixture's digest matches the runner's declared digest before judging.
  A runner that is missing, unverified, fails, times out or reports another fixture cannot yield a
  pass: the run is inconclusive.
- Samples are closed to the scenario: every `selected`, `detail`, `body` and action target must be
  one of the scenario's item keys and every phase must be a known frame phase. Each sample carries
  `mutationBoundary` when the observer took it at a DOM-mutation boundary, so the evidence keeps
  whether a transient mismatch was seen at a frame boundary or only in mutation samples. A runner that reports
  anything else makes the run inconclusive. Raw observer samples, DOM or repository prose are never
  persisted in a report, finding or thread event. Runner failure diagnostics are folded to one line,
  redacted with the display redactor and capped at 240 characters before they may appear in an
  inconclusive run or comparison error, including a fresh-repeat error; raw stderr is never stored
  verbatim, and the thread fallback for an inconclusive comparison is a fixed public sentence.
- Trust anchor: the runner and fixture digests bind the runner identity and fixture format, not the
  fixture's source code. The person-configured executable path is the trust boundary (there is no
  default runner), and the browser runner's digest covers its wrapper, observer and harness files.
  The runner configuration (or `ORBYN_COUNTEREXAMPLES_RUNNER` JSON) may pin that digest with
  `digest`; a capability probe that reports another digest marks the runner unavailable instead of
  trusting it.
- The runner is configured by the person or a test, never by scenario content. The repository's
  browser runner lives under `web/e2e/counterexamples/runner/` and uses the same real service +
  stand-in forge + Playwright harness as the real specs, with synthetic accounts and no production
  credentials. It advertises `reviews.switch-identity.v1` (the real Reviews page),
  `issues.switch-identity.v1` (the real Issues page with synthetic issue fixtures and a connected
  stand-in GitHub tracker), `inbox.draft-preservation.v1` and `chief.model-inheritance.v1` (the two
  code-owned P6 hand-authored pages) and `reviews.switch-identity-fixture.v1` (the calibration
  page). The P6 pages always hold two fixed synthetic items mapped by index, like the calibration
  page; they are test scaffolding, not production app defects. Each P6 fixture has a cost ceiling
  of two schedules and a 30-second replay budget regardless of the runner's advertised allowance.
- For the real Reviews fixture, the runner starts a disposable real service with its own data
  directory, a stand-in forge and synthetic pull requests built from the scenario's items (titles
  are display text only); the calibration fixture serves the hand-authored page without a service
  or forge. It needs
  Node 22+, installed `web/node_modules`, the Playwright headless shell, a built `web/dist` and the
  `orbynd` binary (`ORBYN_BIN` is passed through to the nested service). Configure it on `orbynd`:
  `ORBYN_COUNTEREXAMPLES_RUNNER='{"program":"/path/to/node","args":["/path/to/checkout/web/e2e/counterexamples/runner/runner.mjs"],"cwd":"/path/to/checkout/web"}'`.
  The end-to-end check is `output/real-spec-remote.sh e2e/real/counterexamples/counterexamples-runner.spec.ts`
  from the worktree.

## Calibration fixture

`reviews.switch-identity-fixture.v1` is a code-owned calibration and negative-control fixture,
not a production app. It is the hand-authored Reviews page in
`web/e2e/real/counterexamples/fixtures/reviews.html` (mode `broken`), served by the repository
browser runner through the same frame observer, identity rule, schedule generation, shrinking,
fresh repeats, finding and inline-card path as the real Reviews page. Selecting the second row
moves the header to `#42` while the visible body and enabled review actions still belong to
`#41`; 500 ms later the page settles on the correct `#42` content. A conventional final-state
check passes, while the frame-aware rule reports `bodyMismatch` on the sampled transient.

For this fixture the browser runner serves the hand-authored page directly and does not start the
real service or a stand-in forge; reply holds and cache have no meaning because the page has no
network replies. The end-to-end demonstration is
`web/e2e/real/counterexamples/counterexamples-discovery.spec.ts`: a real service with the
configured browser runner creates a scenario over this fixture in a project thread, runs it, and
checks the failed run, `repeatable` confidence, the reduced sequence, one open finding, the
`crew.counterexample_finding` thread event with its fallback message, no decisions, and the
rendered finding card with its recorded replay. The clean real Reviews runner test
(`counterexamples-runner.spec.ts`) is the positive control and must keep passing: it shows the
healthy app passes every bounded schedule with no finding.

Limits: the calibration fixture has exactly two fixed items (`#41` and `#42`), one seeded
defect on a row switch and a fixed 500 ms transient. It does not exercise reply ordering, cache
state or the real app's network, and it is not evidence that the shipped Reviews page fails. It
demonstrates that discovery, reduction, repetition, persistence and presentation work end to end
on a known transient defect. It is test scaffolding under `web/e2e`; nothing is installed or
seeded into a user's app.

## Run and evidence contract

- A run binds project, scenario id, version and digest, fixture and digest, app revision, runner
  identity, budget and the generated schedules.
- At most one live (proposed or running) run per project. Starting admits the run synchronously
  and persists its completion even if the client disconnects.
- Only an accepted (`active`) scenario version can run; a draft needs a person's acceptance first.
- A cancel transitions the run to cancelled and signals the runner process to stop; a late result
  cannot overwrite the cancellation or become a pass. A changed scenario version or digest, a
  scenario retired during the run, or revoked project trust marks the run stale, never a pass or a
  finding. A service restart marks an interrupted running run inconclusive.
- Rule semantics match the Phase 1 reference judge: a visible mismatch on any sampled frame is a
  failure; a blank panel or the previous item clearly labelled with its own heading and no enabled
  actions is a valid loading frame; a run that ends without the requested item completed is
  inconclusive (`notCompleted`), never a pass and never a finding. The Phase 1 observer's
  mutation-boundary versus frame-boundary evidence class is not carried into production samples
  yet; every sampled mismatch is currently treated as a frame observation.
- Schedules are deterministic from the scenario and its seed. The persisted report contains each
  schedule's label, reply order and outcome, the earliest violating frame, the reduced failing
  sequence, repeat count and confidence (`repeatable`, `unstable`, `inconclusive`).
- A repeatable failure also records the observed, redacted frames of the first failing fresh
  repeat in `ReducedFailure.timeline` (bounded), so the inline replay plays recorded states rather
  than invented ones; a pass keeps no timeline. Samples retain their `mutationBoundary` flag in the
  report, finding and replay evidence. The finding's violation, earliest frame, summary,
  timeline and reduced steps all come from that same fresh-repeat observation.
- A finding is created only for a failing run. Its identity is the scenario version and digest, not
  a run: rerunning the same scenario version while a finding is open, assigned, verifying or
  escalated updates nothing and preserves its repair attempts; a new failure after the finding was
  verified or dismissed starts a new finding. On the comparison path a repeatable base failure is
  classified `preExisting`, not attributed to a bot; a finding from a single run is not re-labelled
  pre-existing yet.

## Findings and repair

- One repair owner is assigned; an independent verifier must be a different bot. Verification
  requires a passing run of the same scenario version, finished after the assignment and not the
  failing run itself. Assignment is accepted only for an open finding or after escalation; an
  active owner is not replaced.
- A repeatable finding in a Ready project automatically selects one repair owner (a Builder writer
  first, otherwise an enabled specialist) and a different independent verifier (a Reviewer first,
  otherwise another enabled specialist), then dispatches the owner through the ordinary Crew
  delegation path and records the task on the assignment. Calibration and P6 hand-authored
  test-scaffolding findings never enter the automatic loop; they stay open for a Person. A queue
  failure rolls a recorded link back to Open. If a redispatch after a failed check cannot be
  queued, the finding escalates with its previous task link and a Needs-you row rather than
  staying assigned without a task. If no Ready roster with two distinct enabled specialists or a
  Chief thread exists, the finding stays open for a Person to assign.
- When the owner task settles, the core dispatches the verifier bot as its own task. When that
  verifier task settles, the core replays the unchanged scenario version and one deterministic
  unseen timing variation (the same steps with the opposite cache state and fresh reply holds, not
  among the discovered schedules) through the approved runner, persists both runs as verification
  runs, and records the verdict with the acting verifier bot and both run ids in
  `CounterexampleFinding.verification`. Both runs must pass to verify the finding. The
  `verificationStarted` claim and `verifierTaskId` on the assignment are written atomically so a
  repeated task-settled signal cannot start a second check. Confidence describes the two
  observations together: Repeatable when they agree and Unstable when they disagree, so a
  single-observation run is never labelled Repeatable. An inconclusive observation, an unavailable
  or mismatched runner or a verification error spends no attempt and invents no verdict; the
  verifier task and claim are cleared and the finding escalates with its Needs-you row so a person
  decides instead of leaving it stuck in Verifying.
- A failed verification increments attempts; below `MAX_FAILED_REPAIRS` (2) the same owner gets one
  new bounded repair task automatically, and at the limit the finding escalates to the person with
  no further automatic dispatch. A passed verification marks it verified. The Person `verify`
  route accepts an optional `variationRunId` and validates it as a second passing run of the same
  scenario version finished after the assignment.
- An escalated finding whose repair was a channel-delegated task (not a formal Crew task row)
  appears in the Needs you inbox as a non-dismissible `task_needs_person` decision row carrying the
  finding's title, reason, project and Chief thread; re-assigning or dismissing the finding clears
  it. A linked Crew task still moves to `needs_person` by its own rule. The Chief-thread escalation
  note is still written.
- Only a person can dismiss a finding or retire a scenario. Dismissal creates no policy.
- Evidence is redacted by default; raw captures are not retained unless explicitly kept.
  Invalidating findings when a linked decision or source is deleted (and marking them
  `needs replay`) is not wired yet; deleting a scenario with an active finding is refused, while
  terminal findings and evidence stay readable until a person deletes them. Settled unbound
  comparisons can be deleted; an open comparison question (running, awaitingDecision, deferred) or
  a comparison bound to Reality is refused deletion.
- A finding in a Chief thread is delivered as a persisted `crew.counterexample_finding` timeline
  event plus a plain fallback message; reopening or compacting the thread redraws the same card
  from the Local finding and run reads. The card hydrates the scenario version the finding
  recorded (not the latest), labels a superseded or retired version as stale, and renders a replay
  with a text equivalent, the reduced sequence and evidence, repair ownership and escalation, and
  a person-only dismissal.
- Routes: `GET /api/crew/projects/{id}/counterexamples` (project view),
  `GET .../scenarios/{scenario}?version=n` (a recorded version), `GET .../runs/{run}`,
  `GET .../findings/{finding}`; Person writes `POST .../scenarios`,
  `POST .../scenarios/{scenario}/revise|accept|retire|run`, `POST .../runs/{run}/cancel`,
  `POST .../findings/{finding}/assign|verify|dismiss`. Comparisons add `GET
  .../comparisons/{comparison}` and Person writes `POST .../comparisons`, `POST
  .../comparisons/{comparison}/decide` and `POST .../comparisons/{comparison}/cancel`.
  Person DELETE routes remove a scenario family, a finished run with no finding, a terminal
  finding or a settled comparison (`DELETE .../scenarios/{scenario}`, `.../runs/{run}`,
  `.../findings/{finding}`, `.../comparisons/{comparison}`), each audited. The Person
  `POST .../retention` sweep trims the oldest terminal rows to optional per-list caps
  (`scenarios`, `runs`, `findings`, `comparisons`) with `dryRun`, auditing each removed row
  as `crew.counterexamples.<kind>.retention`; it refuses when protected rows alone exceed a cap,
  and a dry run writes nothing. At a table cap the
  insert prunes the oldest terminal row
  (superseded/draft/retired scenario not referenced by an active finding, finished unreferenced
  run, terminal finding, settled unbound comparison) in the same transaction instead of refusing
  forever, so a project cannot wedge at a cap. Running and open (awaitingDecision, deferred)
  comparisons are never pruned.

## Four-version comparison

A comparison replays one generated scenario schedule against four frozen variants: the shared
base, candidate A alone, candidate B alone and A + B combined. A Person starts it with the
scenario version and 2 to 8 candidate changes (id, display label, repository paths, behavior
scopes and a frozen revision; each candidate revision is required and must be distinct from the
other compared candidate and the base). Relevance selection keeps only overlapping pairs (shared
behavior scope or behavior-bearing shared path; lockfiles and generated bindings do not count)
and never selects more than four. The highest-ranked relevant pair is the one replayed; when no
pair is relevant, no comparison is created.

- **Variant runner.** The runner must advertise `supportsVariants`. Each comparison
  `RunnerRequest` carries a `variant` (`base`, `a`, `b`, `combined`) naming the slot and both
  candidates' frozen revisions. A runner that cannot build the variants is refused before a
  comparison starts; there is no fallback to comparing the current tree. The repository browser
  runner advertises variants when a person-configured `--variants` map resolves four clean
  checkouts with four distinct commits and trees; each variant is served from its own built UI
  and service binary in a disposable data directory. The map may name a distinct `orbynd` binary
  per slot (`--<slot>-orbynd`), so backend-changing candidate variants run distinct service
  binaries; each observed tree records the SHA-256 of its own configured binary. Runner digest
  pinning (`digest` in the runner config JSON) is checked at the capability probe and a mismatch
  reports the runner unavailable. `web/e2e/counterexamples/runner/README.md`
  documents the map, the `--builder` stamp label and the `.counterexample-build.json` stamp (builder
  label plus sha256 of `tree:<git-tree>` and `status:<porcelain>`, tree and commit); `variants.mjs`
  writes and checks both. Each variant observation returns its observed tree identity (commit, git
  tree object id, custom tree digest, clean flag, canonical physical workspace path, binary and UI
  digests) and its original build stamp (builder, tree digest, tree and commit), retained in the
  comparison evidence for every version. The
  core requires a frozen non-reserved revision for each candidate, matches the observed commit
  against the base or candidate revision, requires all four observed commits and tree digests to
  be distinct, requires the tree unchanged across repeats and records it per version. A
  duplicate, missing, dirty, mismatched or shifting tree is inconclusive. The static calibration
  and P6 hand-authored fixtures cannot attest four trees: a variant runner does not advertise
  them, refuses a variant request for them, and a comparison on them is refused before execution.
  Without a valid variant map the runner reports `supportsVariants: false` and refuses
  comparisons; unit tests exercise the same contract with a controlled variant double. The real
  four-tree spec is opt-in (`ORBYN_COUNTEREXAMPLES_VARIANTS`) and demonstrates frontend variants
  over one shared backend in the shipped demo, or distinct backend binaries when the map names
  them per slot. `.github/workflows/counterexamples-variants.yml` builds four clean variant trees
  with `scripts/counterexamples/build_variants.py` and runs the real four-tree spec and the
  Reality E2E on a schedule and on manual dispatch.
- **Schedules and evidence.** The compared schedule is the scenario's `reversed replies`
  schedule by default (the known mismatch schedule) or an explicit `scheduleId`; a runner that
  offers only one generated schedule falls back to that schedule (recorded on the comparison). Every variant
  is repeated three times from fresh state inside the runner's per-version replay budget (at most
  two minutes); the whole comparison is bounded to four versions' budget. Per version the record
  holds the outcome, repeat confidence, effective status, violation, earliest frame, the observed
  tree identity and the recorded frames of the first replay (bounded); no state is invented for
  display. A version that fails after its first replay keeps that recorded trace, earliest frame
  and violation for inspection, stays inconclusive and accepts no tree identity. Each version
  emits a structured log line with its outcome, status, repeats and elapsed time; a failed
  version logs its bounded, redacted reason. A runner
  failure, timeout, incomplete observation or scenario change during the run is `inconclusive`,
  never a clean pass.
- **Classification.** `clean`, `preExisting` (the shared base fails repeatably; label it, do not
  attribute it), `investigateA`, `investigateB`, `investigateBoth`, `interaction` (only a
  repeatable combined-only failure supports this claim on the compared schedule) or
  `inconclusive`.
- **When the person is asked.** Only when the classification is `clean`, both candidate fixes pass
  the rule on the same schedule, both fresh-repeat sets agree with that pass, and their recorded
  visible states differ observably. A base failure (`preExisting`), an `interaction`, an
  `investigate*` result or an inconclusive combined version never asks the person to choose: the
  comparison records the four versions, classification and reason, and offers no choose/accept
  action, so the card cannot show “both fixes pass” while hiding an interaction or base failure.
  A fix whose repeats contradict its first pass is not a valid choice: the comparison stays
  inconclusive with no question and no rule, and that version's reason says how many fresh repeats
  disagreed. Question traces are bounded to 128 visible
  states; a longer trace makes the comparison inconclusive instead of persisting an unbounded
  question. One fix failing is resolved by
  policy; both failing is `neitherValid`; identical traces are `noObservableDifference`. The
  question carries both recorded traces and the first observable difference; the card renders
  those frames and the description derived from them.
- **Answers and policy.** The answers are choose fix 1, choose fix 2, accept both, decide later
  and dismiss. Only choosing fix 1 or fix 2 records a binding `crew_decisions` row, written in
  the same transaction as the answer with `source_kind = counterexample_comparison`,
  `source_ref_id = comparison id`, a `counterexample_comparison` evidence check bound to the
  compared revision and comparison digest, and `RepoPath` scopes for the pair's behavior-bearing
  paths. Migration 150 widens the decisions CHECK lists for these dedicated values while copying
  every existing row. Accept both, decide later and dismiss record no policy.
- **Stale eligibility.** A comparison binds the scenario version/digest, the checkout revision
  and the comparison digest. When the scenario or checkout revision changes, the old replay
  stays readable but is marked stale: choosing fix 1, fix 2 or accept both is refused and the
  card shows `needs replay`; decide later and dismiss remain available and still record no
  rule. Repeating an identical answer is harmless; a conflicting or second final answer is
  refused. The checkout root is re-resolved and its HEAD is re-read inside the answer transaction
  as well as before it, so a commit or thread worktree change landing between the read and the
  answer write is refused. A Person can cancel a live
  comparison through `POST .../comparisons/{comparison}/cancel`; it marks the comparison
  `inconclusive` (never a pass or a question), signals the runner tree and a late result cannot
  overwrite it. A service restart marks an interrupted running comparison `inconclusive`.
- **Inline experience.** In a Chief thread the question is a persisted
  `crew.counterexample_comparison` event with a plain fallback message, hydrated from the Local
  comparison read. The paired card plays both recorded fixes on one timeline with a text
  equivalent and "the difference in words"; when no question is asked it shows the four version
  results and the recorded failing frame instead. Only the Person can answer.


## Reality measurement producer (Next-Gen Crew #3361)

Counterexamples can export a settled four-version comparison to Parallel Reality through the
in-process contract in `orbyn-core`'s `crew::reality::measured` module. The producer is trusted,
Core-only and never reachable from HTTP, a plugin or a model tool: a caller can only identify an
existing comparison and Reality run; it can never supply a score, a pass or a runner.

- **Explicit binding.** `Core::crew_counterexample_bind_reality(project, run_id, comparison_id,
  candidate_map)` binds a settled comparison to one proposed Reality run. The map is an explicit
  one-to-one mapping from the compared pair's candidate ids to Reality candidate ids; it is never
  inferred from order or labels, and missing, repeated or swapped entries are refused. The
  binding freezes the project, Reality run and initiator (`run.created_by`), base commit, fixture
  digest, scenario id/version/digest, runner identity, schedule, the four observed commits/trees,
  canonical physical workspaces, and the `a_then_b` merge order. Candidate branches must resolve
  to the mapped commits; each candidate must descend from the frozen base; the combined commit
  must be the exact two-parent merge of A then B, optionally followed by linear resolution
  commits. Each candidate must declare its canonical Git checkout root before verification. Exactly two Reality candidates are currently
  supported because the comparison measures one pair; larger runs are refused, not partially
  imported.
- **Independent gates.** `Core::crew_counterexample_verify_gates` runs person-configured
  `GateProfile` commands (no shell; bounded time and output; placeholders limited to frozen ids and
  paths) in each bound candidate workspace at its exact commit/tree. It checks HEAD, tree and a
  clean status before and after each command. Only unmetered profiles are supported.
  Commands share the remaining comparison budget and stop on cancellation or loss of trust. Existing tests, migration compatibility and security
  are mandatory; offline compatibility, accessibility, latency, peak memory and custom metrics are
  optional/required only when the Reality criteria require them. Raw stdout/stderr is never stored:
  receipts keep the command, exit code, duration and output SHA-256/size. A command failure is
  recorded as false evidence; a missing receipt blocks import; a changed workspace invalidates the
  receipt. The verifier is separate from the browser runner and never derives gates from observed
  frames.
- **Preparation and import.** `Core::crew_counterexample_prepare_reality_import` re-checks the
  current scenario, settled comparison, classification, budgets and gate receipts and marks the
  binding ready with an evidence digest. `CounterexampleMeasurementSource::load` performs no
  execution or network I/O: it reads the ready binding, comparison, scenario and receipts,
  recomputes the binding/evidence/measurement digests, verifies the run is still proposed and
  matches the frozen initiator/base/fixture/criteria/mapping, requires every mapped version to be
  a repeat-consistent pass or confirmed failure (`attempts = repeats + 1`; pass failures 0;
  confirmed-failure failures equal attempts; unconfirmed/unstable/incomplete refused), and then
  `Core::import_reality_measurements` records atomically with actor `core:counterexamples` and
  evidence `orbyn://counterexample/comparison/<id>@<digest>`. Refused classifications:
  `preExisting` (baseline broken), `interaction` (combined-only failure; both candidates cannot be
  reported as safe), `inconclusive` and any unconfirmed repeat. Candidate failures (`investigateA`,
  `investigateB`, `investigateBoth`) import as failing candidates; a measured failure stays a
  failure. Missing, deleted or changed gate receipts, moved candidate branches, a cancelled run or
  an overrun budget leave the run proposed and write no candidate evaluation.
- **Storage and migration.** Migration **133** (`crew_counterexamples_reality.sql`) adds
  `crew_counterexample_reality_bindings` and `crew_counterexample_gate_receipts`, separate from
  Next-Gen migrations 128–131, Counterexamples migration 132 and the usage/selection stack
  134–138. Bindings are immutable and gated
  by state/digest; receipts are immutable per candidate with their digest. Binding, gate and
  readiness transitions append their own audit rows; the Reality importer appends
  `candidate_evaluated` rows atomically; candidate branches are never merged or moved by import.
- **Workspace isolation and limits.** The four variant checkouts are person-configured clean
  physical worktrees from the runner's `--variants` map; the runner reports the canonical real path
  and the producer checks that each root is canonical, clean and distinct. Both candidates
  must match their declared `worktreePath` before gates run. The demo executes four frontend trees over a shared service
  binary; backend-changing candidates and Reality-managed workspace leases remain open.
- **No UI change.** The existing Reality Compare card (`crew-reality-compare`, Pass 614) renders
  the imported candidate matrix; this integration adds no screen or control. No design change was
  needed, and none was invented.
- **Proof.** The opt-in `reality_e2e` test runs the real browser runner over four built trees, real
  candidate branches, real independent tests/migration/security commands, then the trusted source
  and importer. Set `ORBYN_COUNTEREXAMPLES_REAL_EVIDENCE` to the destination directory
  for the generated JSON report. The scheduled `.github/workflows/counterexamples-variants.yml`
  runs it with `counterexamples-variants.spec.ts` over the builder's four trees; a missing
  `REAL_REALITY_E2E_OK` marker or evidence file fails the run, so a skip cannot pass.
  Controlled tests use a real Git repository
  with real worktrees, refs, merge commits and gate commands, but a deterministic frame double;
  they are reported separately and never as real browser execution.

## Crew integration

- **Planning context.** When a Chief or Crew planning prompt is built for a trusted project,
  `crew_turn_context` adds a bounded `<crew-counterexample trust="data">` section: the project's
  latest active scenario versions (id, version, title, fixture, rule) and its open, assigned,
  verifying or escalated findings (finding id, title, scenario id/version, state, confidence,
  one-line summary, owner and verifier when assigned), or a short "No counterexamples recorded"
  note. Ordering and de-duplication are deterministic (by id; latest version wins), at most 8
  scenarios and 8 findings within 8000 characters, and stored text is folded to one line and
  escaped so it cannot close the section. Draft, superseded and retired scenarios never enter a
  prompt, an untrusted project gets nothing, and the turn is read-only: no runner starts, no
  repository text is read and the stored fields are data, not authority. Binding policy still
  comes only from `<crew-decision trust="data">`.
- **Correction → draft scenario (`crew_counterexample_draft`).** A lead/Chief Crew tool; channel
  bot and worker threads never see it. Given a short title and a closed allowlisted spec, it
  validates the spec through the contracts types and stores a `draft` scenario bound to an
  explicit person message in the current thread (`messageId` optional, defaulting to this turn's
  person prompt). An assistant/bot message, a Crew note, an injected `<crew-...>` prompt, another
  thread's message, an untrusted project or extra/unknown fields are refused. It never accepts
  the scenario, starts a run, records a finding or writes policy; the person's correction text is
  never copied into the scenario. Core validation rejects a correction source that is not a
  person message on every creation path. The calibration fixture is not in the draft tool's
  allowlisted spec and is refused explicitly; it remains Person-route creatable for demos and
  tests, and a comparison on it is refused before execution.
- **Repair dispatch (`crew_counterexample_dispatch`).** A lead/Chief Crew tool that routes the
  Person-assigned repair owner through the existing `crew_delegate` path as exactly one Crew bot
  task and records that task id in `assignment.taskId`. It refuses an unassigned finding, a
  missing or non-enabled owner/verifier, an owner equal to the verifier, an escalated or already
  dispatched assignment, a finding bound to another conversation and any worker call. It never
  assigns an owner, verifies, decides, merges or changes policy: the Person `assign`/`verify`
  routes remain authoritative. A second owner cannot be assigned while a dispatched task is
  linked. A calibration-scenario finding is refused by `crew_counterexample_dispatch`.
- **Escalation.** After two failed verifications the finding becomes `escalated` and stops
  dispatching; a third verification is refused. Automatic repair dispatch, independent
  verifier-bot dispatch and unseen-variation verification are built into Core (see Findings and
  repair); the Chief dispatch tool still works for a Person-assigned owner. If `assignment.taskId`
  names a Crew task row, the core calls `crew_needs_person` on it, so the existing Needs you inbox
  lists the repair as `task_needs_person` (not dismissible; re-assigning or dismissing the finding
  stops the linked task, while a comparison decision does not touch it). A channel-delegated bot
  task is not a Crew task row: the escalated finding appears in the Needs you inbox as a
  non-dismissible `task_needs_person` decision row with the finding's title, reason, project and
  Chief thread, and the core also wakes the finding's Chief thread with a bounded
  `<crew-counterexample-escalated trust="data">` note. At the limit nothing is re-dispatched
  automatically; a person re-assigns (which resets attempts, clears the old task link and stops
  the linked task) or dismisses.

## Scope and limits

- **Design traceability.** The native experience is designed in `orbyn-designs`
  `artifacts/counterexamples-designs.html` (v1, 18 frames: `cx-finding`, `cx-replay`, `cx-cause`,
  `cx-pair`, `cx-decided`, `cx-outcomes`, `cx-repair`, `cx-loop-stopped`, `cx-probing`, `cx-empty`,
  `cx-error`, `cx-cancelled`, `cx-stale`, `cx-inconclusive`, `cx-narrow`, `cx-narrow-pair`,
  `cx-keyboard`, `cx-motion`). Implemented: the inline finding, the recorded replay with a text
  equivalent and keyboard-accessible frame stepping, the test/evidence panel, dismissal, the
  composer dialog's scenario/comparison/run/finding states, and the paired comparison card (`cx-pair`,
  `cx-decided`, `cx-outcomes`: synchronized two-fix replay, text explanation, choose fix 1 or
  fix 2, accept both, decide later, dismiss, and stale eligibility).
- **Real four-version runner.** The repository browser runner serves four real
  built variant trees from a person-configured `--variants` map, checks their clean commits and
  build stamps, records each observed tree (including the SHA-256 of its own service binary) and
  drives the real Reviews page for base, A, B and A + B. Each slot may name its own `orbynd`
  binary (`--<slot>-orbynd`), supporting backend-changing candidate variants; the shipped demo
  exercises four frontend variants and the opt-in spec asserts each version's configured binary
  digest. The real spec and `reality_e2e` run in scheduled CI; the remaining items in issue #3502
  are follow-ups. The runner is trusted person-configured code; scenario or repository prose is
  never executed.
- **One known schedule per comparison.** The comparison replays the selected schedule (the
  known/reduced check) for all four versions and repeats it for confidence; it does not shrink
  each version separately. The question's frames are the recorded visible states of A and B on
  that schedule.
- **Rule scope.** A chosen behavior saves one project rule scoped to the fixture setting key and
  the pair's behavior-bearing paths. Deriving broader directory or behavior glob scopes, and
  superseding an earlier chosen rule from a later comparison, are follow-ups. Accept both records
  the answer on the comparison only; an explicit "either is valid" project rule would be a
  separate decision.
- **Decision provenance.** Migration 150 adds dedicated `counterexample_comparison` source and
  evidence check kinds for a chosen comparison rule; the comparison is still named through
  `source_ref_id`, its setting key and its rationale, and the evidence check binds the compared
  revision and comparison digest.
- The browser runner observes the Reviews and Issues identity fixtures against a real local
  service and a stand-in forge, and serves the code-owned hand-authored P6 pages
  (`inbox.draft-preservation.v1`, `chief.model-inheritance.v1`) and calibration page
  (`reviews.switch-identity-fixture.v1`) without a service. Those pages are test scaffolding, not
  production app defects; each P6 rule has a negative-control page mode exercised by the fixture
  specs, and both P6 fixtures are bounded to two schedules and 30 seconds. No generic screen
  recording is used.
- The local environment cannot certify macOS WebView rendering; browser results certify the
  Chromium harness under its stated viewport and synthetic data only.
- Counterexamples never authorizes a merge, never expands permissions, never executes scenario or
  repository prose and never promotes an inferred preference into binding policy.
- An unavailable runner reports blocked; it is never replaced by a local build or a simulated pass.
- **Not wired yet.** Post-decision re-evaluation of the losing fix; UI controls for direct
  assign/verify/draft/dispatch (the Person routes and Chief tools exist, the cards show the
  assignment and evidence); and a standalone decision route from a finding (a rule is saved only
  by choosing a fix in an accepted comparison; accept-both records no rule). The trusted Reality
  producer exposes Person routes for binding a settled comparison to a run and importing its
  measured comparison (with an optional person-configured gate profile); gate receipts stay
  Core-owned and no route can supply a score. It currently supports
  Reality runs with exactly two measured candidates, uses person-configured clean variant
  worktrees rather than Reality-managed workspace leases, and the real four-tree spec is opt-in
  locally and in scheduled CI. The remaining items in issue #3502 are follow-ups. The composer
  lists scenarios, comparisons, runs and findings and lets a person
  accept a draft and start or cancel a comparison; a comparison without a bound thread is shown
  in the composer list but not as a thread card. The calibration fixture remains selectable
  through the Person scenario route for demos and tests; it cannot be drafted by the Chief,
  dispatched or compared across variants and is labelled as test scaffolding here and in the
  runner capability list.
