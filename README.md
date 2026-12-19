# Orbyn Engineering

Orbyn Engineering is the Builders app in the Orbyn line: a desktop workspace for
coding agents, with every builder tool inside. It runs on your own Claude, Codex and
other engine accounts, with their own login, inside the
[orbyn-fullstack-skills](https://github.com/orbyn-dev/orbyn-fullstack-skills)
library as the harness. It is free locally, with Pro for remote access and sync. The
core is Rust, the UI is React, and the desktop app is a thin Tauri 2 shell. Desktop
bundles target macOS and Windows (`release.yml`), while `orbynd` and Rust tests also
run on Linux with Landlock/`bwrap` worker confinement
([`crates/orbyn-host/src/confine/linux/mod.rs`](crates/orbyn-host/src/confine/linux/mod.rs)).

- **Documentation hub:** [orbyn-doc](https://github.com/orbyn-dev/orbyn-doc) (public product-line docs: setup, architecture, contributor guides)
- **UI designs:** [orbyn-designs](https://github.com/orbyn-dev/orbyn-designs) (open-source UI design frames and briefs)

Orbyn apps share four promises: private by design, local first, one account and agent
ready. Memory, Review gate, Skills, Diagrams, Security audit and Inspect are features
inside this app, not separate apps.

The code is our own. [UPSTREAM.md](UPSTREAM.md) lists the outside programs,
protocols and packages it uses.

> [!IMPORTANT]
> The app is not finished. Run `python3 scripts/count-parity.py` for the current
> count of [docs/parity.md](docs/parity.md). There are no releases yet.

## What it does

- **Threads with real engines.** Claude through its CLI, Codex through its app
  server, any Agent Client Protocol agent, AG-UI agents and plain terminal tools.
  Orbyn never reads or stores engine credentials.
- **Built-in skills library.** The app ships a snapshot of the library and sets it
  up by itself on first start, then updates it in the background. There is no
  setup screen.
- **Projects in place.** Add any folder. Nothing is cloned or moved. Worktrees go
  in a `<repo>-wt/<purpose>/` sibling folder.
- **Approvals and modes.** Supervised by default, with every write checked by the
  approval gate. Full access and the other modes are offered too.
- **Source control.** Diffs, checkpoints, commit, push, pull requests and branch
  switching from a thread.
- **Terminals, files, preview and search** in the side panels.
- **Model, reasoning effort and speed** read live from each engine, so the choices
  match your plan.
- **Engine updates** from the app, through the installer that owns each binary.
- **Memory.** Persistent personal and project lessons remembered across sessions,
  with agent suggestions ("Needs you") and 10-second Undo soft-deletes.
- **Session plans.** Preview an accepted plan and its progress before creating a linked,
  empty Supervised Solo session in the same project. Crew assignments stay in the
  original session. Nothing runs until you send a message.
- **Settings › Connections** and **empty-thread starter prompts** on live threads.
- **Node engine host (`engine-host/`).** Sidecar running engine SDKs (Claude, Cursor,
  OpenCode, Muse, ACP, Codex, Pi) over newline-JSON stdio.
- **Code Mode (on by default).** `CoreConfig::code_mode` (`ORBYN_CODE_MODE`) is on by
  default (`=0` or `=false` opts out) to run multi-tool scripts in `crates/orbyn-code-sandbox` (QuickJS).
- **Crew Preview (on by default).** `CoreConfig::crew_preview` (`ORBYN_CREW_PREVIEW`) is
  on by default (`=0` or `=false` opts out) for multi-agent Crew workflows:
  Independent Oracle, Swim Lanes person messaging, reviewer lane writes (`CardMenu` UI),
  and the `CrewPanelTab` 5 compact views (Background, Merge queue, Dashboard, Capacity,
  Coverage).

## Status of features

The [screen inventory](docs/design-inventory.md#screens-231) maps these features to the current UI.

| Feature | Where to find it |
| --- | --- |
| Skills library | Search and open skills at `#/skills`. Thread Activity shows **Loaded** for a recorded skill load, with its source and library revision when available. |
| Memory | Review personal and project entries at `#/memory`. A skill load provides no evidence of memory retrieval. |
| Review gate | `#/gate` opens Crew with Crew Preview enabled and standalone history otherwise. The thread Gate shows automated checks for supported worker runs. Passing checks grants no human approval. |
| Diagrams | **Diagram this run** in Crew Activity shows recorded assignments, evidence links, Mermaid source and SVG export. Standalone diagram authoring remains planned. |
| Security audit | Beta. Open **Private security review** from the thread Tools tab or `#/security-review` (`#/security-review/{reportId}`, `#/security-review/{reportId}/findings/{findingId}`) for owner-only local reviews on trusted projects. |
| Inspect | Beta. Open **Inspect artifact** from the thread Tools tab or `#/inspect` for local, zero-retention metadata inspection of Mach-O, ELF, PE, and ZIP files. |

The plan's line for this app is "Free locally, Pro for remote access and sync", and its
subscription line says "Teams later". `Sign in to Orbyn` is built in
[`web/src/features/account`](web/src/features/account); 3 screens (`Connect Orbyn Planner`,
`Remote access and pairing`, `On a phone`) plus the phone offline state remain
preview-only in inventory, with the `#/preview/*` hash routes (`account`,
`connect-planner`, `pair-phone`, `phone`, `phone-offline`) kept in
[`web/src/features/platform`](web/src/features/platform); see
[docs/design.md](docs/design.md#planned-with-the-orbyn-platform).

## Layout

| Path | What it holds |
| --- | --- |
| `crates/orbyn-contracts` | Wire types. They generate `web/src/generated`. |
| `crates/orbyn-util` | Shared `CoreError`, helpers, `util::swr` cache and test utilities. |
| `crates/orbyn-host` | Child processes, child-env scrubbing, confinement, terminals, shell and IDE bridge. |
| `crates/orbyn-store` | SQLite durable state, migrations, runs, threads, crew and session-plan storage. |
| `crates/orbyn-code-sandbox` | QuickJS + TypeScript sandbox for Code Mode. |
| `crates/orbyn-core` | Product behaviour: runs, drivers, workspace, approvals, crew; re-exports `store`, `host`, `util` and builds `orbyn-confine`. |
| `crates/orbynd` | The local service and CLI (`orbynd`, `orbyn`, `orbyn-fake-engine`): transport only. |
| `engine-host` | Node host running engine SDKs over stdio. |
| `web` | The React UI, shared by the desktop app and the browser. |
| `desktop/src-tauri` | The default thin Tauri 2 desktop shell (excluded from root workspace). |
| `desktop/src-gpui` | Opt-in GPUI / RSCode desktop host for ADE ↔ IDE mode (excluded from root workspace). |
| `scripts` | Bundling, release, architecture guardrails and parity tools. `library.lock` pins the bundled library. |
| `docs` | Architecture, setup, deployment, parity list, design and design inventory, handoff. |

[docs/architecture.md](docs/architecture.md) is the contract: its product rules
and lifecycles govern every change.

## Build and run

For a clean-machine walkthrough on macOS and Windows, see [setup](docs/setup.md).
For staging, web/Docker serving, Cloudflare, desktop packaging and health checks,
see [deployment](docs/deployment.md).

You need Rust 1.90 or later, Node.js 22 (`>=22.22.2 <23`, matching `.nvmrc`,
`web/package.json` and `engine-host/package.json`), npm 11.4.0 and Git. To use an
engine, install it and sign in with its own tool, for example `claude` or `codex`.

Run the service with a UI build:

```bash
cd web && npm ci && npm run build
```

```bash
cargo run -p orbynd --bin orbynd -- serve --ui-dir web/dist
```

It prints a local address and a session token. It binds to loopback only.

Run the UI against its mock API while you work on it. Set `ORBYN_API` to a
running service's address to use the real one instead:

```bash
cd web && npm run dev
```

Build the desktop app, after `npm ci` in `web`. This bundles the service, the UI
and the skills library pinned in `scripts/library.lock`:

```bash
cd desktop && npm ci && npm run build
```

## Checks

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

```bash
cd web && npm run check && npm test
```

Automatic pull-request workflows include `CI` (`ci.yml`; light/affected scope, or full with
`full-ci` or paths outside the light allowlist), `Arch guardrails` (`arch-guardrails.yml`),
`UI screenshots` (`pr-ui-evidence.yml`), `Title` (`pr-title.yml`), `Commit trailers`
(`pr-commit-trailers.yml`), `PR AI usage` (`pr-ai-usage.yml`) and `Contributor licence
agreement` (`cla.yml`). On pushes to `main`, `CI` runs the full suite and `Main red`
(`main-red.yml`) tracks failures; `Release` (`release.yml`), `CodeQL` and `Dependabot` are
active. Nine optional workflows remain disabled on GitHub (`ui-preview.yml`,
`ui-preview-cleanup.yml`, `labeler.yml`, `account-e2e.yml`, `ci-retry.yml`, `ci-timing.yml`,
`opengrep.yml`, `real-smoke.yml`, `soak.yml`). `main` takes changes only through pull
requests with one code-owner approval. See [CONTRIBUTING.md](CONTRIBUTING.md#protected-main).

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md). Each area of the code has a maintainer,
listed there and in [.github/CODEOWNERS](.github/CODEOWNERS), who is asked for
review automatically.

Report vulnerabilities privately, as [SECURITY.md](SECURITY.md) describes.
Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md).

## License

Source-available under the [PolyForm Strict License 1.0.0](LICENSE): the source is
readable, but the license allows personal, non-commercial use only, with no copies,
changes or resale. Third-party packages keep their own licenses; see
[web/NOTICE](web/NOTICE) and [UPSTREAM.md](UPSTREAM.md).
