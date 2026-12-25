# Crates

Each crate has one role. Dependencies point one way:
- `orbynd -> orbyn-core -> {orbyn-crew, orbyn-issues, orbyn-scm, orbyn-devices, orbyn-redaction, orbyn-store, orbyn-host, orbyn-util, orbyn-code-sandbox, orbyn-harness, orbyn-contracts}`
- `orbyn-crew -> {orbyn-scm, orbyn-redaction, orbyn-store, orbyn-host, orbyn-util, orbyn-contracts}`
- `orbyn-issues -> {orbyn-scm, orbyn-store, orbyn-util, orbyn-contracts}`
- `orbyn-devices -> {orbyn-redaction, orbyn-host, orbyn-util, orbyn-contracts}`
- `orbyn-scm -> {orbyn-host, orbyn-util, orbyn-contracts}`
- `orbyn-redaction -> {orbyn-store, orbyn-util, orbyn-contracts}`
- `{orbyn-store, orbyn-host} -> {orbyn-util, orbyn-contracts}` and `orbyn-util -> orbyn-contracts`

| Crate | Role | Owns |
| --- | --- | --- |
| [orbyn-contracts](orbyn-contracts/README.md) | Contract | Wire types shared with the UI; generates `web/src/generated` |
| `orbyn-util` | Utilities | `CoreError`, shared helpers (`path_patterns`, `link_scan`, `device_name`, `text_models`), `util::swr` cache, primitives and test helpers |
| `orbyn-host` | Host | Child processes, child-env scrubbing, confinement, blocks store, terminals, shell and IDE bridge |
| `orbyn-store` | Store | SQLite durable state, migrations, runs, threads, crew, session plans and scoped settings |
| `orbyn-redaction` | Redaction | Secret detectors, custom patterns, surface redactors, ledger, and Crew H1/H2 scrub/guards (depends on `orbyn-contracts`, `orbyn-util`, `orbyn-store`) |
| `orbyn-devices` | Devices | Android AVD and iOS simulator discovery, actions, element trees, and tool settings (depends on `orbyn-contracts`, `orbyn-util`, `orbyn-host`, `orbyn-redaction`) |
| `orbyn-scm` | SCM | Git runner/diff/worktree, Jujutsu, Forge CLIs for GitHub/GitLab/Azure/Forgejo, commit text, attribution, hunk staging, and `sem` VCS engine (depends on `orbyn-contracts`, `orbyn-util`, `orbyn-host`) |
| `orbyn-issues` | Issues | GitHub, GitLab, Linear, Azure DevOps, and Forgejo issue tracker clients, parsers, templates, and contract matrix (depends on `orbyn-contracts`, `orbyn-util`, `orbyn-store`, `orbyn-scm`) |
| `orbyn-crew` | Crew | Crew domain state machines, bot drain, channel wake, goals, autopilot blast/shell/policy scanners, routing/scoring, check kinds, futures, backtest, capacity, oracle, and workspace guards (depends on `orbyn-contracts`, `orbyn-util`, `orbyn-host`, `orbyn-store`, `orbyn-redaction`, `orbyn-scm`) |
| `orbyn-code-sandbox` | Sandbox | QuickJS script executor and TypeScript type-stripper for Code Mode |
| [orbyn-harness](orbyn-harness/README.md) | Harness | Pure, acyclic first-party model turn loop and frozen `HarnessEvent` stream behind `EngineDriver` |
| [orbyn-core](orbyn-core/README.md) | Provider | Product orchestration (`Core`), `agents`, `conversation`, `governance`, `project`, `browser`, `tools`, `account`, `settings`, `operations`, `memory`, facades/adapters for the extracted domain crates, and `orbyn-confine` |
| [orbynd](orbynd/README.md) | Consumer | HTTP, SSE and WebSocket transport (`routes/` by area, `http/` shared plumbing), access control and the CLI (`cli/`) |

`desktop/src-tauri` and `desktop/src-gpui` sit outside this workspace (`exclude` in `Cargo.toml`)
and depend on none of these crates. They start `orbynd` as a process.

A new crate needs its own ownership, distribution or build-isolation reason. A new
capability usually belongs in a group folder inside `orbyn-core` instead.
