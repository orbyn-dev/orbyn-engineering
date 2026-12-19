# Counterexamples browser runner

`runner.mjs` is the repository's approved Counterexamples runner. It serves the allowlisted
Reviews fixture through a disposable real `orbynd` and a stand-in forge, drives the allowlisted
schedule with Playwright, and returns observed frames plus the observed tree identity. The core
judges every frame; the runner never decides a pass, finding or policy.

## Commands

- `node runner.mjs --capabilities` prints `RunnerCapabilities` (name, version, digest, fixtures,
  max schedules, budget, `supportsVariants`).
- The core normally starts it with stdin as a `RunnerRequest` JSON and reads one
  `RunnerResponse` from stdout.
- `--variants <file>` opts into four-version comparisons. With a valid map the runner reports
  `supportsVariants: true`, advertises the real `reviewsSwitchIdentity` and `issuesSwitchIdentity`
  fixtures (the static calibration and P6 hand-authored pages cannot attest four trees), and
  refuses any variant request without a matching variant target.
- A runner digest pin is set in the runner configuration JSON passed to the service, for example
  `{"program":"/opt/node/bin/node","args":[".../runner.mjs"],"cwd":"/path/to/web","digest":"<sha256>"}`;
  `--capabilities` reports the digest and a pin mismatch makes the core report the runner
  unavailable instead of running it.

## Variant map (`--variants`)

The person-configured map names four clean checkouts, their built UIs and the service binary
(`orbynd` may differ per slot; `variants.mjs map` accepts `--<slot>-orbynd <binary>`):

```json
{
  "base":     { "root": "/abs/checkout-base",     "orbynd": "/abs/orbynd", "ui": "/abs/ui-base",     "commit": "<40-hex>" },
  "a":        { "root": "/abs/checkout-a",        "orbynd": "/abs/orbynd", "ui": "/abs/ui-a",        "commit": "<40-hex>" },
  "b":        { "root": "/abs/checkout-b",        "orbynd": "/abs/orbynd", "ui": "/abs/ui-b",        "commit": "<40-hex>" },
  "combined": { "root": "/abs/checkout-combined", "orbynd": "/abs/orbynd", "ui": "/abs/ui-combined", "commit": "<40-hex>" }
}
```

Rules enforced before a comparison starts: every checkout is clean; base, A, B and combined are
four distinct commits, four distinct trees and four distinct canonical physical workspaces;
`commit`, when present, equals the checkout HEAD; the configured per-slot binary exists; each UI has `index.html` and
`.counterexample-build.json`; the stamp names its builder; and the stamp's `treeDigest`, `tree`
and `commit` equal the checkout's current tree state. The build stamp formula and schema are:

```
treeDigest = sha256("tree:" + `git rev-parse HEAD^{tree}` + "\nstatus:" + `git status --porcelain`)
{"builder":"variants.mjs","treeDigest":"<treeDigest>","tree":"<tree>","commit":"<commit>"}
```

An empty status (a clean tree) is required; `--builder <label>` records the builder (default `variants.mjs`). Write the stamp and map with:

```sh
# after building a variant's UI into its own dist directory:
node web/e2e/counterexamples/runner/variants.mjs stamp --root /abs/checkout-base --ui /abs/ui-base --builder "npm run build"
# repeat for a, b and combined, then:
node web/e2e/counterexamples/runner/variants.mjs map --orbynd /abs/orbynd --out /abs/variants.json \
  --base-root /abs/checkout-base --base-ui /abs/ui-base \
  --a-root /abs/checkout-a --a-ui /abs/ui-a \
  --b-root /abs/checkout-b --b-ui /abs/ui-b \
  --combined-root /abs/checkout-combined --combined-ui /abs/ui-combined
# backend-changing candidates: add --a-orbynd /abs/orbynd-a (repeat for base/b/combined)
```

Run the opt-in real-build spec with the map and binary:

```sh
cd web
ORBYN_BIN=/abs/orbynd ORBYN_COUNTEREXAMPLES_VARIANTS=/abs/variants.json ORBYN_E2E_BUILT_UI= \
  ORBYN_E2E_PORT=5288 PLAYWRIGHT_BROWSERS_PATH=0 \
  npx playwright test e2e/real/counterexamples/counterexamples-variants.spec.ts --reporter=line
```

The reproducible four-tree fixture is `scripts/counterexamples/build_variants.py`: from a clean
checkout with `web/node_modules` and a built `orbynd` it creates `<out>/project` (main at the
base commit, `reality/candidate-a`/`-b`, an A-then-B merge), four clean detached worktrees,
builds and stamps each UI and writes `<out>/variants.json`. Base is heading-only loading, A blank
loading, B labelled loading with body and combined B resolved over A:
```sh
python3 scripts/counterexamples/build_variants.py --source . --out /tmp/counterexamples-variants \
  --orbynd target/debug/orbynd --node "$(command -v node)"
```
`.github/workflows/counterexamples-variants.yml` runs the builder, the variant spec and
`reality_e2e` on a schedule and manual dispatch, failing on a missing evidence file or
`REAL_REALITY_E2E_OK` marker. The spec still skips locally without `ORBYN_COUNTEREXAMPLES_VARIANTS`;
default CI runs the single-tree discovery, fixture and clean-runner specs.
Each variant observation returns
`observedTree { commit, tree, treeDigest, clean, workspace, binaryDigest, uiDigest, buildStamp }`:
`tree` is the git tree object id (`git rev-parse <commit>^{tree}`), `treeDigest` is the custom
SHA-256 over the tree id and porcelain status, `workspace` is the canonical real checkout path
(the isolation receipt), and `buildStamp { builder, treeDigest, tree, commit }` is the original
`.counterexample-build.json` stamp retained in comparison evidence (the spec also writes each
variant's original stamp into its evidence JSON). Reality's trusted importer checks `tree` against
the candidate commit and uses `workspace` as the candidate's isolated workspace id.

## Trust boundary

The runner and fixture digests bind the runner identity (runner source, fixture pages, observer and
service shims, plus the variant map digest). The person-configured executable path and variant map
are the trust boundary: the runner is trusted code, not a sandbox for scenario or repository prose.
Changing `reviews.html`, `empty.html`, `fixtures.ts` or any runner file changes the runner digest and
an identity mismatch refuses a run or comparison.
