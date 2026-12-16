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
| `orbyn-contracts::crew::counterexamples` | Closed wire types for scenarios, runs, findings, comparisons, runner protocol (including the variant request) and the project view. Generated TS lives in `web/src/generated/`. |
| `orbyn-crew::counterexamples` | Pure, IO-free validation, bounded schedule generation, frame-rule judging, shrinking, four-version classification, relevant pair selection and decision-needed detection. No subprocess, no browser, no store. |
| `orbyn-store` (migration 128) | `crew_counterexample_scenarios`, `crew_counterexample_runs`, `crew_counterexample_findings`, `crew_counterexample_comparisons`; one checked transition per transaction; startup marks lost running runs and comparisons inconclusive. |
| `orbyn-core::crew::counterexamples` | Scenario validation and digests, runner boundary and capability verification, run lifecycle, judging, shrink orchestration, findings, repair routing, four-version comparison orchestration and person answers. |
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
evidence binds the exact version and digest. A correction-derived draft is provisional until a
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
- A cancel transitions the run to cancelled and signals the runner process to stop; a late result
  cannot overwrite the cancellation or become a pass. A stale scenario version or digest marks
  the run stale. A service restart marks an interrupted running run inconclusive.
- Schedules are deterministic from the scenario and its seed. The persisted report contains each
  schedule's label, reply order and outcome, the earliest violating frame, the reduced failing
  sequence, repeat count and confidence (`repeatable`, `unstable`, `inconclusive`).
- A repeatable failure also records the observed, redacted frames of the first failing fresh
  repeat in `ReducedFailure.timeline` (bounded), so the inline replay plays recorded states rather
  than invented ones; a pass keeps no timeline.
- A finding is created only for a failing run, once per run. The base version's failure is labelled
  pre-existing when four-version evidence is available, not attributed to a bot.

## Findings and repair

- One repair owner is assigned; an independent verifier must be a different bot. Verification
  checks the unchanged scenario and an unseen variation.
- A failed verification increments attempts; at the configured limit the finding escalates to the
  person instead of looping. A passed verification marks it verified.
- Only a person can dismiss a finding or retire a scenario. Dismissal creates no policy.
- Evidence is redacted by default; raw captures are not retained unless explicitly kept. Deleting
  a linked source invalidates dependent evidence and yields `needs replay`, never a stale pass.
- A finding in a Chief thread is delivered as a persisted `crew.counterexample_finding` timeline
  event plus a plain fallback message; reopening or compacting the thread redraws the same card
  from the Local finding and run reads. The card renders a replay with a text equivalent, the
  reduced sequence and evidence, repair ownership and escalation, and a person-only dismissal.
- Routes: `GET /api/crew/projects/{id}/counterexamples` (project view), `GET .../scenarios/{scenario}`,
  `GET .../runs/{run}`, `GET .../findings/{finding}`; Person writes `POST .../scenarios`,
  `POST .../scenarios/{scenario}/revise|accept|retire|run`, `POST .../runs/{run}/cancel`,
  `POST .../findings/{finding}/assign|verify|dismiss`. Comparisons add `GET
  .../comparisons/{comparison}` and Person writes `POST .../comparisons` and `POST
  .../comparisons/{comparison}/decide`.

## Four-version comparison

A comparison replays one generated scenario schedule against four frozen variants: the shared
base, candidate A alone, candidate B alone and A + B combined. A Person starts it with the
scenario version and 2 to 8 candidate changes (id, display label, repository paths and behavior
scopes, and an optional tree/ref). Relevance selection keeps only overlapping pairs (shared
behavior scope or behavior-bearing shared path; lockfiles and generated bindings do not count)
and never selects more than four. The highest-ranked relevant pair is the one replayed; when no
pair is relevant, no comparison is created.

- **Variant runner seam.** The runner must advertise `supportsVariants`. Each comparison
  `RunnerRequest` carries a `variant` (`base`, `a`, `b`, `combined`) naming the slot and the
  two candidate ids/revisions. A runner that cannot build the variants is refused before a
  comparison starts; there is no fallback to comparing the current tree. The repository browser
  runner reports `supportsVariants: false`, so comparisons stay unavailable through it until a
  real frontend-variant runner exists; tests use a controlled variant-aware runner.
- **Schedules and evidence.** The compared schedule is the scenario's `reversed replies`
  schedule by default (the known mismatch schedule) or an explicit `scheduleId`. Every variant
  is repeated three times from fresh state inside the two-minute budget. Per version the record
  holds the outcome, repeat confidence, effective status, violation, earliest frame and the
  recorded frames of the first replay (bounded); no state is invented for display. A runner
  failure, timeout, incomplete observation or scenario change during the run is `inconclusive`,
  never a clean pass.
- **Classification.** `clean`, `preExisting` (the shared base fails repeatably; label it, do not
  attribute it), `investigateA`, `investigateB`, `investigateBoth`, `interaction` (only a
  repeatable combined-only failure supports this claim on the compared schedule) or
  `inconclusive`.
- **When the person is asked.** Only when both candidate fixes pass the rule on the same
  schedule and their recorded visible states differ observably. One fix failing is resolved by
  policy; both failing is `neitherValid`; identical traces are `noObservableDifference`. The
  question carries both recorded traces and the first observable difference; the card renders
  those frames and the description derived from them.
- **Answers and policy.** The answers are choose fix 1, choose fix 2, accept both, decide later
  and dismiss. Only choosing fix 1 or fix 2 records a binding `crew_decisions` row, written in
  the same transaction as the answer with `source_kind = person_direct`,
  `source_ref_id = comparison id`, a `project_test` evidence check bound to the compared
  revision and comparison digest, and `RepoPath` scopes for the pair's behavior-bearing paths.
  Accept both, decide later and dismiss record no policy.
- **Stale eligibility.** A comparison binds the scenario version/digest, the checkout revision
  and the comparison digest. When the scenario or checkout revision changes, the old replay
  stays readable but is marked stale: choosing fix 1, fix 2 or accept both is refused and the
  card shows `needs replay`; decide later and dismiss remain available and still record no
  rule. Repeating an identical answer is harmless; a conflicting or second final answer is
  refused. A service restart marks an interrupted running comparison `inconclusive`.
- **Inline experience.** In a Chief thread the question is a persisted
  `crew.counterexample_comparison` event with a plain fallback message, hydrated from the Local
  comparison read. The paired card plays both recorded fixes on one timeline with a text
  equivalent and "the difference in words"; when no question is asked it shows the four version
  results and the recorded failing frame instead. Only the Person can answer.

## Scope and limits

- **Design traceability.** The native experience is designed in `orbyn-designs`
  `artifacts/counterexamples-designs.html` (v1, 18 frames: `cx-finding`, `cx-replay`, `cx-cause`,
  `cx-pair`, `cx-decided`, `cx-outcomes`, `cx-repair`, `cx-loop-stopped`, `cx-probing`, `cx-empty`,
  `cx-error`, `cx-cancelled`, `cx-stale`, `cx-inconclusive`, `cx-narrow`, `cx-narrow-pair`,
  `cx-keyboard`, `cx-motion`). Implemented: the inline finding, the recorded replay with a text
  equivalent and keyboard-accessible frame stepping, the test/evidence panel, dismissal, the
  composer dialog's scenario/run/finding states, and the paired comparison card (`cx-pair`,
  `cx-decided`, `cx-outcomes`: synchronized two-fix replay, text explanation, choose fix 1 or
  fix 2, accept both, decide later, dismiss, and stale eligibility).
- **Comparison execution is a controlled seam.** The four-version path runs through a
  variant-aware `RunnerRequest`; the repository browser runner observes only the current tree
  and reports `supportsVariants: false`. Building real base/A/B/combined frontend variants in a
  disposable runner is the remaining follow-up; until then a real device refuses comparisons
  rather than simulating them.
- **One known schedule per comparison.** The comparison replays the selected schedule (the
  known/reduced check) for all four versions and repeats it for confidence; it does not shrink
  each version separately. The question's frames are the recorded visible states of A and B on
  that schedule.
- **Rule scope.** A chosen behavior saves one project rule scoped to the fixture setting key and
  the pair's behavior-bearing paths. Deriving broader directory or behavior glob scopes, and
  superseding an earlier chosen rule from a later comparison, are follow-ups. Accept both records
  the answer on the comparison only; an explicit "either is valid" project rule would be a
  separate decision.
- **Decision provenance reuse.** The decisions tables pin closed CHECK lists for source and
  evidence kinds. A chosen comparison rule therefore reuses `person_direct` and `project_test`
  and identifies the comparison through `source_ref_id`, its setting key and its rationale;
  dedicated `counterexample_comparison` values need a migration that rebuilds those CHECK
  constraints and are a follow-up.
- Early fixtures cover Reviews and Issues identity while switching, driven by a real browser
  against a real local service and a stand-in forge. No generic screen recording is used.
- The local environment cannot certify macOS WebView rendering; browser results certify the
  Chromium harness under its stated viewport and synthetic data only.
- Counterexamples never authorizes a merge, never expands permissions, never executes scenario or
  repository prose and never promotes an inferred preference into binding policy.
- An unavailable runner reports blocked; it is never replaced by a local build or a simulated pass.
