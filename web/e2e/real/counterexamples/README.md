# Counterexamples Phase 1: frame-aware Reviews identity proof

This folder is the mechanism proof for the `reviews.switch-identity.v1` counterexample fixture.
It is importable by the future browser runner (`web/e2e/counterexamples/`) as well as by the
Phase 1 real-service spec.

| File | Role |
| --- | --- |
| `observer.ts` | Injected frame-level observer + types + Playwright `reset`/`mark`/`snapshot`/`stop` helpers |
| `identityRule.ts` | Reference `identity` rule judge (the Rust engine owns the authoritative judgement) |
| `fixtures.ts` | Real-service fixture data, synthetic item map, fixture digests, hand-authored fixture serving |
| `fixtures/reviews.html` | Hand-authored Reviews-style page: `broken`, `blank`, `labeled`, `labeled-actions` modes |
| `fixtures/issues.html` | Hand-authored Issues-style page (`broken`, `blank`, `labeled`, `empty`) for the Issues negative controls |
| `fixtures/inbox-draft.html` | Hand-authored P6 Inbox -> Chat draft preservation page (`ok`, `broken`, `empty`) |
| `fixtures/chief-inherit.html` | Hand-authored P6 Chief model/effort inheritance page (`ok`, `broken`, `empty`) |
| `fixtures/empty.html` | Empty-page negative control |
| `issues-fixtures.spec.ts` | Hand-authored Issues fixture negative controls |
| `counterexamples-issues.spec.ts` | Real Issues page + browser runner positive control |
| `p6-fixtures.spec.ts` | Hand-authored P6 negative controls and positive page controls |
| `counterexamples-p6.spec.ts` | Real service + browser runner positive controls within the bounded P6 budgets |
| `reviews-identity.spec.ts` | Real Reviews + hand-authored fixture Playwright tests and evidence output |
| `reviews-fixtures.spec.ts` | Hand-authored fixture controls (transient, legitimate loading, empty page) |
| `counterexamples-runner.spec.ts` | Real service + browser runner over the clean Reviews page (positive control) |
| `counterexamples-discovery.spec.ts` | Real service + browser runner over the calibration fixture: finding, event and rendered card |
| `counterexamples-variants.spec.ts` | Opt-in (`ORBYN_COUNTEREXAMPLES_VARIANTS`) real four-tree comparison through `--variants`; see `../../counterexamples/runner/README.md` |

`counterexamples-runner.spec.ts` and `counterexamples-discovery.spec.ts` run the browser runner in
single-tree mode. Four-version comparison mode, the `--variants` map schema and the
`.counterexample-build.json` stamp are documented in `web/e2e/counterexamples/runner/README.md`.
`fixtures/reviews.html` and `fixtures/empty.html` are part of the runner identity (`DIGEST_FILES`),
so editing either page changes the runner digest; the fixture name/format digest stays as declared
in `fixtures.ts`. The calibration fixture (`reviewsSwitchIdentityFixture`) is test scaffolding: a
variant-aware runner does not advertise it and refuses a variant request for it.

## Observer contract (`orbyn.counterexamples.frame-observer.v1`)

Inject before the app's scripts, with a key map from raw DOM identifiers to the scenario's
synthetic item keys and an optional `surface` (`reviews` by default, `issues` for the Issues
list/detail DOM, `inbox` or `chief` for the P6 `data-ce-key` pages):

```ts
await page.addInitScript(installFrameObserver, {
  keyMap: { "41": "old", "#41": "old", "First review": "old", "42": "new", "#42": "new", "Second review": "new" },
  scenario: "reviews.switch-identity.v1 / cold out-of-order",
});
```

The observer starts at document start. It samples at every animation-frame boundary, at every
DOM-mutation batch, and once more on `stop()`. `window.__orbynFrameObserver` exposes `start()`,
`reset()` (clears samples/violations/marks and restarts the clock), `mark(name)`, `sample()`,
`stop()` and `result()`.

### Sample JSON (exactly `CounterexampleSample` in `orbyn-contracts`)

`samples` are camelCase, closed (`deny_unknown_fields` in Rust) and optional keys are omitted
when the frame shows no such item:

```json
{ "seq": 14, "tMs": 431, "phase": "switching", "selected": "new", "detail": "new", "body": "old", "actions": ["old"], "loading": false, "completed": false }
```

| Field | Meaning |
| --- | --- |
| `seq` | 0-based sample index; every recorded sample increments by one |
| `tMs` | Integer milliseconds since install or last `reset()` (u64) |
| `phase` | Semantic frame state: `idle`, `loading`, `settling`, `switching`, `settled` (see below) |
| `selected` | Selected row's synthetic item key; omitted when no row is selected |
| `detail` | Item key the visible detail title/header names; omitted for a blank/skeleton panel or no detail |
| `body` | Item key the visible body belongs to; omitted when no body is visible |
| `actions` | Sorted unique item keys targeted by ENABLED actions; `[]` when none |
| `loading` | `true` while a loading/checking state is shown (skeleton, `Checking for updates…`, rail loading) |
| `completed` | `true` when not loading, selected = detail = body, and every enabled action targets that same item |

`phase`: `settled` when `completed`; `loading` when loading and no body/actions; `settling` when
loading with content still visible (e.g. a kept review labelled with its own item); `switching`
when non-loading content is shown without completion; `idle` when nothing is shown.

### DOM adapter

The observer reads the orbyn Reviews DOM contract (mirrored by the hand-authored fixture):

- selected row: visible `[role=listbox][aria-label=Pull requests] [role=option][aria-selected=true]`;
  key from `data-pr-id`, `.pulls-rail-num` (`#41`), aria-label or text, mapped through `keyMap`;
- detail root: visible `article.pull-page`; a skeleton (`.pull-title-skel`, `.pull-page-skel` or
  `[aria-label=Loading pull request]`) yields no `detail`; otherwise key from `data-pr-id`,
  `.pull-sub-meta` (`#41 · repo`), `[data-page-title]` or the article's aria-label;
- body: visible `.pull-summary`; owner from `data-pr-owner`/`data-pr-id` or a `PR-<number>` marker
  in its text (the fixture bodies are `Synthetic review body PR-41.` / `PR-42.`);
- actions: visible, enabled `a[href]`, `button`, `[role=button]` inside the detail root, excluding
  tabs/options/menu items and `#/` in-app links; target from `data-pr-target`, a `pull` URL
  (`/pull/41`, `/pulls/41`, `/pullrequest/41`), nearest `[data-pr-owner]`, else the detail key;
- loading: a skeleton, a visible `[role=status]` starting `Checking for updates`/`Loading`, or a
  `.pulls-rail-empty` starting `Loading`.

A frame sampled at a DOM-mutation boundary carries `mutationBoundary: true`; the browser runner
copies the observer's `meta.mutationBoundaries` seqs onto the returned samples as well. The
Issues adapter reads the selected issue row, detail heading, `.iss-body` marker, enabled actions
and loading state; the P6 adapter reads `[data-ce-option][aria-selected='true']`,
`[data-ce-detail]`, `[data-ce-body]` and enabled actions inside `[data-ce-surface]`.

`result()` also returns evidence-only fields: `contract`, `rule`, `violations`, `marks`,
`meta.mutationBoundaries` (seqs sampled at a DOM-mutation boundary; every other seq is a frame
boundary), `meta.durationMs`, `meta.keyMap`, `meta.url` (path + hash, no query token).

## Identity rule

Lead clarification, 16 Dec 2026: the rule is the visible DETAIL heading vs visible BODY vs
ENABLED action targets. It is not a blind selected-vs-detail check during loading.

- `bodyMismatch`: a body is visible while the detail names no item, or names another item.
- `actionMismatch`: an enabled action target is not the detail's item (or the detail names none).
- `detailMismatch`: the frame is NOT loading and the selected row names a different item than the detail.
- `notCompleted`: a run outcome, not a frame; no completed frame for the requested item was observed.

Legitimate loading frames pass: a blank/skeleton panel (`loading=true`, no detail/body/actions) or
the previous item clearly labelled (`loading=true`, detail = body = previous, actions empty) even
while another row is selected. The broken fixture instead switches the header to the new item
while the old body and enabled old actions remain: bodyMismatch + actionMismatch, and it fails the
frame-aware check even though its final state is correct.

Verdicts: `fail` if any frame violates the rule; else `pass` if completion was observed for the
requested item; else `inconclusive` (`notCompleted`) - an empty page or a reply that never landed
cannot pass. A mismatch seen at a frame boundary (`evidenceClass: frame-boundary`) is visible; a
mismatch seen only in mutation samples is labelled `mutation-only`.

## Fixtures and digests

- `reviews.switch-identity.v1`: items `old` = `#41` `First review`, `new` = `#42` `Second review`.
- `fixture_digest = sha256("orbyn-counterexample-fixture:v1:<fixture name>")`:
  `reviews.switch-identity.v1` -> `18374e65d693c93ddc12b80305a3aeaaa7b76b80e1fb0949a0cb9a169f201bb6`,
  `issues.switch-identity.v1` -> `20afcb4564fb99d156a386dab89973fa74000ad32beef061637f70b715a110f6`.
- Real service: `startProject({ forge: realReviewsFixtures })`; hold `GET .../pulls/41` and
  `GET .../pulls/42` with `page.route`, release out of order.
- Hand-authored: `serveReviewsFixture(page, { mode, transientMs, hold })` serves
  `fixtures/reviews.html` on `http://counterexample.orbyn.test`; `releaseHandAuthoredFixture(page)`
  ends a held transient; `readHandAuthoredFixtureState(page)` reads the fixture's own state.

## Calibration fixture

`reviews.switch-identity-fixture.v1` is the third closed fixture (`CounterexampleFixture::
ReviewsSwitchIdentityFixture`, wire value `reviewsSwitchIdentityFixture`), digest
`e09a5af287802e6207365cbae5e22db918de42a7ae9006ec3ae83d05dcae79ea`. It is the code-owned
calibration / negative-control fixture: the hand-authored `fixtures/reviews.html` page in
`broken` mode, served through the browser runner so a real product run discovers its transient
`bodyMismatch`, reduces and repeats it, creates a finding and inline event, and renders the
finding card. It is test scaffolding, not a production app. The clean real Reviews runner test
(`counterexamples-runner.spec.ts`) stays the positive control.

## Running

```sh
# from repo/orbyn-engineering-wt/counterexamples-web
../../../output/real-spec-remote.sh e2e/real/counterexamples/reviews-identity.spec.ts
```

Evidence JSON, per-scenario `.samples.json` arrays and screenshots are written to
`web/test-results/phase1/` (rsynced back from the box) and copied to
`output/crew-counterexamples/evidence/phase1/`.
