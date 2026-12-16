# Counterexamples

Counterexamples is a Crew capability: executable engineering memory, bounded counterexample
discovery and playable engineering decisions. It lives inside the existing Crew conversation and
shared Crew state; it adds no dashboard, no separate navigation and no parallel permission model.

The research proposal is [the Counterexamples research plan](../output/crew-counterexamples/research-plan.md)
in the engineering workspace. This document is the product contract once implemented.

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
  accessible text explanation let the person choose one, accept both, defer or dismiss. A choice
  becomes a person-owned decision rule and a reusable scenario; defer or dismiss binds nothing.

## Layers

| Layer | Owns |
| --- | --- |
| `orbyn-contracts::crew::counterexamples` | Closed wire types for scenarios, runs, findings, runner protocol and the project view. Generated TS lives in `web/src/generated/`. |
| `orbyn-crew::counterexamples` | Pure, IO-free validation, bounded schedule generation, frame-rule judging, shrinking and four-version classification. No subprocess, no browser, no store. |
| `orbyn-store` (migration 128) | `crew_counterexample_scenarios`, `crew_counterexample_runs`, `crew_counterexample_findings`, `crew_counterexample_comparisons`; one checked transition per transaction; startup marks lost running runs inconclusive. |
| `orbyn-core::crew::counterexamples` | Scenario validation and digests, runner boundary and capability verification, run lifecycle, judging, shrink orchestration, findings, repair routing. |
| `orbynd` routes | Transport only: `/api/crew/projects/{id}/counterexamples...`. Reads are Local; mutations are Person routes behind Crew Preview and the local-device gate. |
| Web | Native inline finding, replay and decision controls in the Crew/Chief conversation; no new dashboard. |

## Scenario contract

A scenario is a small declarative record. It is not code and cannot name a program, file path, URL,
selector, script, executable skill or model instruction:

- `fixture`: an allowlisted, code-owned fixture: `reviews.switch-identity.v1` or
  `issues.switch-identity.v1`. Each fixture has a digest the runner must report.
- `items`: 2 to 4 synthetic items `{ key, label, title }`; keys are lower-case letters, digits, `-`
  or `_`; labels and titles are short display lines without control characters or secrets.
- `rule`: `identity` (the selected row must match the visible detail heading, body and enabled
  action targets on every frame) or `completion` (the requested item becomes visible; a loading
  frame passes only when it shows no mismatched content).
- `steps`: 1 to 8 allowlisted steps: open the surface, select an item, wait for an item. The first
  step opens the surface. `identity` needs two different selections; `completion` needs a
  selection and a wait for that item.
- `cache`: `cold` or `warm`.
- `source`: where it came from: an explicit correction (thread and optional selected message), an
  accepted decision, or a manual person write.

Validation rejects hostile shapes: unknown fixtures, too many items or steps, unknown items,
control characters, secrets and credentials. A selector-looking title is harmless text; the runner
never interprets scenario text as an instruction.

Each scenario version has a canonical digest over format, fixture version and digest, title and
spec. A revision appends version `n + 1` and marks version `n` superseded in one transaction;
evidence binds the exact version and digest. A scenario names at most one source; a correction
must name a thread in the project and a message that belongs to that thread. A manual write is
active at once; a correction-derived proposal is created as a draft and stays provisional until a
person accepts it. Scenarios become binding project policy only through the person-owned decision
route; a scenario never promotes itself.

## Runner contract

Execution is gated on an explicitly configured runner, never a default: `ORBYN_COUNTEREXAMPLES_RUNNER`
names a program (JSON `{program, args, cwd}` or a bare path). The program runs out of process with
a scrubbed environment and bounded time and output. No local Rust build fallback exists.

- Capability probe: `program args... --capabilities` prints a `RunnerCapabilities` JSON object
  (name, version, digest, fixtures with digests, max schedules, replay budget).
- One run: write one `RunnerRequest` JSON line to stdin, close stdin; read one `RunnerResponse`
  JSON object from stdout. The runner executes the given fixture and `RunnerSchedule`, observes
  the frames and returns samples, completion and duration; it never chooses steps or judges the rule.
- The core checks that the fixture's digest matches the runner's declared digest before judging.
  A runner that is missing, unverified, fails, times out or reports another fixture cannot yield a
  pass: the run is inconclusive.
- Samples are closed to the scenario: every `selected`, `detail`, `body` and action target must be
  one of the scenario's item keys and every phase must be a known frame phase. A runner that reports
  anything else makes the run inconclusive; raw observer, DOM or repository text is never persisted
  in a report, finding or thread event.
- Trust anchor: the runner and fixture digests bind the runner identity and fixture format, not the
  fixture's source code. The person-configured executable path is the trust boundary (there is no
  default runner), and the browser runner's digest covers its wrapper, observer and harness files;
  pinning a runner digest in configuration is not implemented yet.
- The runner is configured by the person or a test, never by scenario content. The repository's
  browser runner lives under `web/e2e/counterexamples/runner/` and uses the same real service +
  stand-in forge + Playwright harness as the real specs, with synthetic accounts and no production
  credentials. It advertises `reviews.switch-identity.v1` only today; an Issues scenario is
  refused instead of passing.
- The runner starts a disposable real service with its own data directory, a stand-in forge and
  synthetic pull requests built from the scenario's items (titles are display text only). It needs
  Node 22+, installed `web/node_modules`, the Playwright headless shell, a built `web/dist` and the
  `orbynd` binary (`ORBYN_BIN` is passed through to the nested service). Configure it on `orbynd`:
  `ORBYN_COUNTEREXAMPLES_RUNNER='{"program":"/path/to/node","args":["/path/to/checkout/web/e2e/counterexamples/runner/runner.mjs"],"cwd":"/path/to/checkout/web"}'`.
  The end-to-end check is `output/real-spec-remote.sh e2e/real/counterexamples/counterexamples-runner.spec.ts`
  from the worktree.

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
  than invented ones; a pass keeps no timeline. The finding's violation, earliest frame, summary,
  timeline and reduced steps all come from that same fresh-repeat observation.
- A finding is created only for a failing run. Its identity is the scenario version and digest, not
  a run: rerunning the same scenario version while a finding is open, assigned, verifying or
  escalated updates nothing and preserves its repair attempts; a new failure after the finding was
  verified or dismissed starts a new finding. The base version's failure is labelled pre-existing
  when four-version evidence is available, not attributed to a bot.

## Findings and repair

- One repair owner is assigned; an independent verifier must be a different bot. Verification
  requires a passing run of the same scenario version, finished after the assignment and not the
  failing run itself. Assignment is accepted only for an open finding or after escalation; an
  active owner is not replaced.
- A failed verification increments attempts; at the configured limit the finding escalates to the
  person instead of looping. A passed verification marks it verified.
- Not wired yet: an explicit unseen-variation verification run, an acting-verifier identity on the
  verification record, and an assignment digest. The Person routes remain the only writers.
- Only a person can dismiss a finding or retire a scenario. Dismissal creates no policy.
- Evidence is redacted by default; raw captures are not retained unless explicitly kept. Deleting
  a linked source invalidates dependent evidence and yields `needs replay`, never a stale pass.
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
  `POST .../findings/{finding}/assign|verify|dismiss`.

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
  person message on every creation path.
- **Repair dispatch (`crew_counterexample_dispatch`).** A lead/Chief Crew tool that routes the
  Person-assigned repair owner through the existing `crew_delegate` path as exactly one Crew bot
  task and records that task id in `assignment.taskId`. It refuses an unassigned finding, a
  missing or non-enabled owner/verifier, an owner equal to the verifier, an escalated or already
  dispatched assignment, a finding bound to another conversation and any worker call. It never
  assigns an owner, verifies, decides, merges or changes policy: the Person `assign`/`verify`
  routes remain authoritative. A second owner cannot be assigned while a dispatched task is
  linked.
- **Escalation.** After two failed verifications the finding becomes `escalated` and stops
  dispatching; a third verification is refused. If `assignment.taskId` names a Crew task row,
  the core calls `crew_needs_person` on it, so the existing Needs you inbox lists the repair as
  `task_needs_person` (not dismissible; answered by re-assigning or deciding). A
  channel-delegated bot task is not a Crew task row: for it, or when no task is linked, the core
  wakes the finding's Chief thread with a bounded `<crew-counterexample-escalated trust="data">`
  note and relies on the escalated card. Nothing is re-dispatched automatically; a person
  re-assigns (which resets attempts and clears the old task link) or decides.

## Scope and limits

- **Design traceability.** The native experience is designed in `orbyn-designs`
  `artifacts/counterexamples-designs.html` (v1, 18 frames: `cx-finding`, `cx-replay`, `cx-cause`,
  `cx-pair`, `cx-decided`, `cx-outcomes`, `cx-repair`, `cx-loop-stopped`, `cx-probing`, `cx-empty`,
  `cx-error`, `cx-cancelled`, `cx-stale`, `cx-inconclusive`, `cx-narrow`, `cx-narrow-pair`,
  `cx-keyboard`, `cx-motion`). Implemented so far: the inline finding, the recorded replay with a
  text equivalent and keyboard-accessible frame stepping, the test/evidence panel, dismissal, and
  the composer dialog's scenario/run/finding states. Paired comparison and the choose/accept-both/
  defer controls belong to the four-version phase and are not wired yet.
- Early fixtures cover Reviews and Issues identity while switching, driven by a real browser
  against a real local service and a stand-in forge. No generic screen recording is used.
- The local environment cannot certify macOS WebView rendering; browser results certify the
  Chromium harness under its stated viewport and synthetic data only.
- Counterexamples never authorizes a merge, never expands permissions, never executes scenario or
  repository prose and never promotes an inferred preference into binding policy.
- An unavailable runner reports blocked; it is never replaced by a local build or a simulated pass.
- **Not wired yet.** Four-version comparison execution and the paired comparison/decision controls
  (`cx-pair`, `cx-decided`, `cx-outcomes`); a tool that dispatches the independent verifier bot or
  records its verdict (the Person `verify` route is the only verdict path); an Inbox needs-you row
  for a channel-delegated repair task (it is not a Crew task row, so its escalation is the
  escalated finding card plus the Chief thread note); automatic owner dispatch on finding creation
  or on the second failed verification; decision promotion into project policy; an Issues fixture
  in the browser runner; mutation-only evidence labelling; and the assign/verify/draft/dispatch UI.
  Finding creation, run settlement and the four thread-event writes are separate transactions (a
  crash between them can leave a failed run without its card); scenario-run, finding and
  comparison lists are bounded with no cleanup route yet.
