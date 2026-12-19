# Orbyn Engineering app

Picking this project up? Start with [docs/handoff.md](docs/handoff.md), the public
product-line docs hub at [orbyn-doc](https://github.com/orbyn-dev/orbyn-doc) and the
open-source design repo at [orbyn-designs](https://github.com/orbyn-dev/orbyn-designs).

Read [docs/architecture.md](docs/architecture.md) before changing behavior. Its
hard product rules and lifecycles are the contract; change that document in the
same commit as any change to them.

## Layout

- `crates/orbyn-contracts`: wire types. Run `npm run generate` in `web` after edits.
- `crates/orbyn-core`: all product behavior, in capability groups under `src/`.
  A new module joins a group in [its README](crates/orbyn-core/README.md#groups),
  and a new group adds its own README and a row there.
- `crates/orbyn-code-sandbox`: QuickJS + TypeScript sandbox for Code Mode.
- `crates/orbynd`: transport and CLI only.
- `engine-host/`: Node host running engine SDKs over stdio.
- `web`: React UI. No Tauri imports, no lifecycle rules.
- `desktop/src-tauri`: thin shell.
- Folder-architecture refactor: rules, target tree and units in [docs/refactor.md](docs/refactor.md).

## Designs

Designs: the UI follows the public open-source repository
[orbyn-designs](https://github.com/orbyn-dev/orbyn-designs), the one source of truth:
`artifacts/` holds the published designs, `artifacts.json` indexes them, and `briefs/`
holds the design-match brief. Read it from a current clone (`git pull` first), never
from a copy in a temp folder, and never edit `artifacts/` here. Match the designs
exactly, in Light, Dark and Dim, including copy and motion; take every value from the
design source. A UI change cites the artifact version and frame ids it builds, or links
the design pull request there, and a pull request that changes `web/` names its frames
in the description's `Frames built:` line ([docs/match-kit.md](docs/match-kit.md)); automatic
UI previews are disabled. Follow the [PR template](.github/pull_request_template.md)
even when supplying a custom body. For visible changes, tick the UI box and embed sanitized before and
after screenshots of the running app in the description. Reopen the saved PR and
verify both images render in each row before marking ready or merging. If capture
or upload fails, keep the draft and report the blocker. Local paths, measurements
and design links alone do not qualify.

Anything not designed or not in the plan goes to the Orbyn
Product UI/UX Designer before it is built; never invent it. Public files may link
[orbyn-designs](https://github.com/orbyn-dev/orbyn-designs) and
[orbyn-doc](https://github.com/orbyn-dev/orbyn-doc); never link any private internal plan.

## Checks

Run architecture guardrails and affected suites before opening or merging a pull request:

```bash
python3 scripts/check_rust_arch.py && python3 scripts/structure_audit.py --check scripts/structure-baseline.json && node web/scripts/arch-check.mjs
```

`engine-host` is a separate npm package: `cd engine-host && npm ci && npm test` runs
its tests, which neither command below reaches.

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

```bash
cd web && npm run check && npm test
```

`desktop/src-tauri` is excluded from the root workspace and has its own `Cargo.lock`, so
both commands above never build or test it: run `cargo test` in `desktop/src-tauri` too
when you change the shell ([desktop/README.md](desktop/README.md#testing)).

Pull requests automatically run `CI` (light/affected scope, or full with `full-ci` or
paths outside the light allowlist), `Title`, `Commit trailers`, `PR AI usage`,
`Arch guardrails`, and `Contributor licence agreement`. Pushes to `main` and
[manual CI](CONTRIBUTING.md#manual-ci) (`workflow_dispatch`, default `mode=full`) run
the full multi-OS suite, and `Main red` tracks failures on `main`. Check for an
equivalent run first. Use `mode=affected` only for bounded, low-risk changes. Use
`mode=diagnose-web` to investigate Web and E2E failures on a broader branch. Verify the
revision and jobs that ran. Diagnostic results never replace full verification.

## Delivery

[CONTRIBUTING.md](CONTRIBUTING.md) holds the detail. Standing orders:

- Parity work: one branch per section and one small commit per completed row
  ([branches and commits](CONTRIBUTING.md#branches-and-commits)). Merge `main` into
  active branches at least daily and deliver ready green batches daily.
- Each checkout and worktree builds into its own `target/`; never share one
  `CARGO_TARGET_DIR` ([why](CONTRIBUTING.md#keep-cargo-artifacts-private-to-each-worktree)).
- Merge by merge commit, never squash, after running local checks and the
  UI screenshots check. Full `CI` runs on pushes to `main`, `full-ci` pull requests,
  pull requests changing paths outside the light allowlist, and manual `workflow_dispatch`.
  Never weaken a check or merge red
  ([protected main](CONTRIBUTING.md#protected-main)).
- Commit `web/src/generated` in the same commit as every contract change.
- No agent or tool attribution in commits, titles or branch names. AI use goes only
  in the pull request's [AI usage](CONTRIBUTING.md#ai-usage) section.
- Titles are `type(scope): summary`, at most 72 characters ([titles](CONTRIBUTING.md#titles)).
- Anything deferred gets an issue before the pull request merges
  ([leaving work behind](CONTRIBUTING.md#leaving-work-behind)).

Windows and macOS are both supported desktop targets, and `orbynd` plus Landlock/`bwrap`
worker confinement also run on Linux. Never add a Unix-only path, shell or signal
without its Windows branch and a test on the CI matrix.

Shared engineering methods live in the outer `orbyn-fullstack-skills` workspace.
Do not copy them into this repository.
