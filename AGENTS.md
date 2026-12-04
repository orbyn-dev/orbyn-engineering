# Orbyn Engineering app

Picking this project up? Start with [docs/handoff.md](docs/handoff.md).

Read [docs/architecture.md](docs/architecture.md) before changing behavior. Its
hard product rules and lifecycles are the contract; change that document in the
same commit as any change to them.

## Layout

- `crates/orbyn-contracts`: wire types. Run `npm run generate` in `web` after edits.
- `crates/orbyn-core`: all product behavior, in capability groups under `src/`.
  A new module joins a group in [its README](crates/orbyn-core/README.md#groups),
  and a new group adds its own README and a row there.
- `crates/orbynd`: transport and CLI only.
- `web`: React UI. No Tauri imports, no lifecycle rules.
- `desktop/src-tauri`: thin shell.
- Folder-architecture refactor: rules, target tree and units in [docs/refactor.md](docs/refactor.md).

## Designs

Designs: the UI follows the private repository orbyn-dev/orbyn-designs, the one source of truth: `artifacts/` holds the published designs, `artifacts.json` indexes them, and `briefs/` holds the design-match brief. Read it from a current clone (`git pull` first), never from a copy in a temp folder, and never edit `artifacts/` here. Match the designs exactly, in Light, Dark and Dim, including copy and motion; take every value from the design source. A UI change cites the artifact version and frame ids it builds, or links the design pull request there, and a pull request that changes `web/` names its frames in the description's `Frames built:` line ([docs/match-kit.md](docs/match-kit.md)); the UI preview workflow posts screenshots of our own screens from it, and is disabled on GitHub at the moment. Anything not designed or not in the plan goes to the Orbyn Product UI/UX Designer before it is built; never invent it. The repository is private, so a contributor without access gets the frames they need in their issue. Public files never link the private plan or the design artifact pages.

## Checks

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

```bash
cd web && npm run check && npm test
```

## Delivery

[CONTRIBUTING.md](CONTRIBUTING.md) holds the detail. Standing orders:

- Parity work: one branch per section and one small commit per completed row
  ([branches and commits](CONTRIBUTING.md#branches-and-commits)). Merge `main` into
  active branches at least daily and deliver ready green batches daily.
- Each checkout and worktree builds into its own `target/`; never share one
  `CARGO_TARGET_DIR` ([why](CONTRIBUTING.md#keep-cargo-artifacts-private-to-each-worktree)).
- Merge only with every required check green on the current head, by merge commit,
  never squash. Never weaken a check or merge red ([protected main](CONTRIBUTING.md#protected-main)).
- Commit `web/src/generated` in the same commit as every contract change.
- No agent or tool attribution in commits, titles or branch names. AI use goes only
  in the pull request's [AI usage](CONTRIBUTING.md#ai-usage) section.
- Titles are `type(scope): summary`, at most 72 characters ([titles](CONTRIBUTING.md#titles)).
- Anything deferred gets an issue before the pull request merges
  ([leaving work behind](CONTRIBUTING.md#leaving-work-behind)).

Windows and macOS are both supported targets. Never add a Unix-only path, shell
or signal without its Windows branch and a test on the CI matrix.

Shared engineering methods live in the outer `orbyn-fullstack-skills` workspace.
Do not copy them into this repository.
