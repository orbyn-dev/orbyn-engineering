# Crates

Each crate has one role. Dependencies point one way:
`orbynd -> orbyn-core -> orbyn-contracts` (with `orbyn-core -> orbyn-code-sandbox` for
Code Mode).

| Crate | Role | Owns |
| --- | --- | --- |
| [orbyn-contracts](orbyn-contracts/README.md) | Contract | Wire types shared with the UI; generates `web/src/generated` |
| [orbyn-core](orbyn-core/README.md) | Provider | Every product rule and effect, grouped by capability |
| `orbyn-code-sandbox` | Sandbox | QuickJS script executor and TypeScript type-stripper for Code Mode |
| [orbynd](orbynd/README.md) | Consumer | HTTP, SSE and WebSocket transport (`routes/` by area, `http/` shared plumbing), access control and the CLI (`cli/`) |

`desktop/src-tauri` sits outside this workspace and depends on none of these
crates. It starts `orbynd` as a process.

A new crate needs its own ownership, distribution or build-isolation reason. A new
capability usually belongs in a group folder inside `orbyn-core` instead.
