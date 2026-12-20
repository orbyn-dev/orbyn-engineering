# Counterexamples browser runner

A person-configured, out-of-process runner for the Counterexamples capability. The core never
starts a browser or reads a scenario as a command: it validates a declarative scenario, generates
a bounded set of schedules, and sends one `RunnerRequest` to this program over stdio. The runner
drives the real Reviews page in Chromium through the repository's verified Playwright harness (or
the hand-authored broken Reviews calibration page), returns the observed frames, and the core
judges them.

## Protocol

`node web/e2e/counterexamples/runner/runner.mjs`

- `--capabilities` prints one `RunnerCapabilities` JSON object and exits: name, version, digest,
  fixtures (with digests), `maxSchedules` (8) and `budgetMs` (120000).
- Otherwise it reads one `RunnerRequest` JSON from stdin and prints one `RunnerResponse` JSON to
  stdout. The response carries `ok`, the runner identity, fixture and digest, `completed`, the
  `CounterexampleSample` frames and `durationMs`. A failure answers `ok: false` with a short
  reason; it never invents a pass.

The runner identity digest covers this wrapper, the schedule entry, the observer, the fixture
definitions and the shared e2e service helper, so a changed harness reports a different runner.

## Configure the core

Set `ORBYN_COUNTEREXAMPLES_RUNNER` on the `orbynd` process to a JSON object or a bare program path:

```json
{"program":"/opt/node/bin/node","args":["/path/to/checkout/web/e2e/counterexamples/runner/runner.mjs"],"cwd":"/path/to/checkout/web"}
```

Requirements for that checkout:

- Node 22+, `web/node_modules` installed (`npm ci`), and the Playwright headless shell installed
  (`npm run test:e2e:install`).
- The production UI built (`npm run build` or the e2e `global-setup`), since the runner starts the
  real service serving `web/dist`.
- The service binary. `ORBYN_BIN` is honoured and passed through to the nested real service;
  otherwise the runner uses `../target/debug/orbynd` relative to its checkout, as the e2e specs do.
- No production credentials. The runner starts a disposable real service with its own data dir,
  a stand-in forge and synthetic pull requests; it is offline (`ORBYN_OFFLINE=1`).

With no runner configured, the core reports the runner unavailable and never records a pass.

## Fixtures

- `reviews.switch-identity.v1` — observed. Two to four synthetic items become open, review-requested
  pull requests; their titles are display text from the scenario. The schedule's steps select rows,
  reply holds delay each item's detail GET so replies can land out of order, and warm cache visits
  the selected items first. The frame observer records `selected`, `detail`, `body`, enabled
  `actions`, `loading` and `completed` on every sampled frame.
- `reviews.switch-identity-fixture.v1` — the code-owned calibration fixture. Exactly two synthetic
  items map to the hand-authored page's `#41` and `#42`; no real service, stand-in forge or
  network replies start for it. The page is always served in `broken` mode with a 500 ms
  transient, so selecting `#42` briefly shows its heading over `#41`'s body and enabled actions,
  then settles correctly. Reply holds and cache are ignored. It is test scaffolding, not a
  production app; the clean real page above is the positive control.
- `issues.switch-identity.v1` — observed against the real Issues page. Two to four synthetic items
  become open issues on the stand-in GitHub tracker; the schedule selects rows, detail holds delay
  each item's read, and the observer reads the selected issue row, detail heading, body marker,
  enabled actions and loading state with the same frame contract. `issues-fixtures.spec.ts` holds
  the negative controls (broken/labeled/empty hand-authored Issues page);
  `counterexamples-issues.spec.ts` is the positive control.
- `inbox.draft-preservation.v1` and `chief.model-inheritance.v1` — code-owned hand-authored P6 pages
  served without a service (two fixed synthetic items mapped by index, like the calibration
  fixture). They demonstrate the strict `preservation` and `inheritance` rules with
  `p6-fixtures.spec.ts` negative controls and `counterexamples-p6.spec.ts` positive runs, bounded
  to two schedules and 30 seconds.

## End-to-end proof

```sh
# from repo/orbyn-engineering-wt/counterexamples
../../../output/real-spec-remote.sh e2e/real/counterexamples/counterexamples-runner.spec.ts
```

This starts a real service with `ORBYN_COUNTEREXAMPLES_RUNNER` pointing at this runner, creates a
Reviews scenario, runs it through the core and checks that a clean page passes every bounded
schedule with repeatable evidence and no finding.

The paired discovery demonstration uses the calibration fixture:

```sh
# from repo/orbyn-engineering-wt/counterexamples
../../../output/real-spec-remote.sh e2e/real/counterexamples/counterexamples-discovery.spec.ts
```

It creates a scenario over `reviews.switch-identity-fixture.v1` in a project thread, runs it
through the same core and runner, and checks the failed run, repeatable reduction, one open
finding, inline thread event and rendered finding card. The clean run above must keep passing.

## Frame observer and fixture proof

The observer itself is shared with the Phase 1 proof in `web/e2e/real/counterexamples/`
(`observer.ts`, `fixtures.ts`, `identityRule.ts`, the hand-authored fixture pages and
`reviews-identity.spec.ts`); see that folder's README for the observer contract and rule semantics.
