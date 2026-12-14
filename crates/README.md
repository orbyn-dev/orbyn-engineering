# Crates

Each crate has one role. Dependencies point one way:
`orbynd -> orbyn-core -> {orbyn-store, orbyn-host, orbyn-util, orbyn-code-sandbox, orbyn-contracts}`,
`{orbyn-store, orbyn-host} -> {orbyn-util, orbyn-contracts}`, and `orbyn-util -> orbyn-contracts`.

| Crate | Role | Owns |
| --- | --- | --- |
| [orbyn-contracts](orbyn-contracts/README.md) | Contract | Wire types shared with the UI; generates `web/src/generated` |
| `orbyn-util` | Utilities | `CoreError`, shared helpers, `util::swr` cache and test helpers |
| `orbyn-host` | Host | Child processes, child-env scrubbing, confinement, blocks store, terminals, shell and IDE bridge |
| `orbyn-store` | Store | SQLite durable state, migrations, runs, threads, crew, session plans and scoped settings |
| `orbyn-code-sandbox` | Sandbox | QuickJS script executor and TypeScript type-stripper for Code Mode |
| [orbyn-core](orbyn-core/README.md) | Provider | Product rules and effects grouped by capability; re-exports `store`, `host` and `util`, and builds `orbyn-confine` |
| [orbynd](orbynd/README.md) | Consumer | HTTP, SSE and WebSocket transport (`routes/` by area, `http/` shared plumbing), access control and the CLI (`cli/`) |

`desktop/src-tauri` and `desktop/src-gpui` sit outside this workspace (`exclude` in `Cargo.toml`)
and depend on none of these crates. They start `orbynd` as a process.

A new crate needs its own ownership, distribution or build-isolation reason. A new
capability usually belongs in a group folder inside `orbyn-core` instead.
