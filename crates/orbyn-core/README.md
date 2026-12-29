# orbyn-core

All product behaviour: what Orbyn decides and every effect it has. Transport lives
in [orbynd](../orbynd/README.md). The rules that govern this crate are in
[docs/architecture.md](../../docs/architecture.md).

## Contract

`Core` and `CoreConfig` (from `app`) assemble the service, and `CoreError` (from
`error`) carries each failure's stable client code. Every other public item is
reached through its group, for example `orbyn_core::source_control::git`.

## Consumers

- `orbynd`: the HTTP API, streams, CLI and its integration tests.

Kernel plugin guide: [docs/kernel-plugins.md](../../docs/kernel-plugins.md) explains how to add a
first-party read capability through the compiled Kernel.

## Groups

Each folder under `src/` owns one capability. A new module joins an existing
group; a new group adds its own `README.md` and a row here.

| Group | Owns |
| --- | --- |
| [agents](src/agents/README.md) | Engine registry, drivers, engine sessions and history, model selection, usage |
| [conversation](src/conversation/README.md) | Threads and runs: admission, composer, questions, checkpoints, changes, automations, published pages, search |
| [crew](src/crew/README.md) | Crew (Preview, on by default; `ORBYN_CREW_PREVIEW=0` opts out): the router, `crew_start`, `crew_report`, the verifier, the loop guard, Chief-of-Staff channel/drain queues and the bus (`crew_post`, `crew_ask`, the board); the protocol's objects live in contracts and `orbyn-store` |
| [governance](src/governance/README.md) | Policy, the approval gate, the computer gateway and the outbound request list |
| [project](src/project/README.md) | Projects, the managed workspace, project files, icons and images, setup, checkout files |
| [source_control](src/source_control/README.md) | Git, Jujutsu, forge CLIs, commit text and review guides |
| [vcs](src/vcs/README.md) | Local-only semantic diff, impact, certification, and entity lookup via `sem` |
| [devices](src/devices/README.md) | Local Android AVDs and iOS simulators, their actions, and one writer per device |
| [browser](src/browser/README.md) | Preview tabs, their bridge, recordings and remote images |
| [tools](src/tools/README.md) | The per-run MCP server, Orbyn's agent tools, MCP Apps and skills |
| [account](src/account/README.md) | The optional account's settings sync core: record, merge, allowlist-only apply, outbox and one worker per zone; inactive while the sign-in gate is `Off` |
| [settings](src/settings/README.md) | Preferences, keybindings and the environment's published identity |
| [redaction](src/redaction/README.md) | Secret redaction: the recognised formats, the person's patterns, per-surface and per-project settings; Crew's fixed rule |
| [operations](src/operations/README.md) | Diagnostics, local traces, telemetry export, maintenance and updates |
| `credentials` | macOS keychain storage for engine API keys (`engine-credentials` feature) |
| `issues` | Project issue tracker bindings and reads (behind `CoreConfig::issues`) |
| `library` | Library workflow runs and bindings |
| `profiles` | Workspace and thread profiles |
| `repos` | Multi-repository membership and views (behind `CoreConfig::multi_repo`) |

Shared by every group, at the crate root: `app` (assembly, the local Planner grant and discovery file in `app::planner`, and
`Core::crew: CrewRuntime` for Crew subsystems) and `memory` (persistent cross-session
memory entries), plus re-exports and thin `Core` facades over sibling workspace crates:
`error`, `util` (including `util::swr`, the stale-while-revalidate cache that slow reads
answer from; see [Instant reads](../../docs/architecture.md#instant-reads)) and `testing`
from `orbyn-util`, `host` (child processes, inherited environment, confinement, terminals
and the desktop shell bridge; see [orbyn-host](../orbyn-host/src/README.md)) from
`orbyn-host`, `store` (durable SQLite state) from `orbyn-store`, and the extracted domain
crates `orbyn-redaction`, `orbyn-devices`, `orbyn-scm`, `orbyn-issues`, and `orbyn-crew`
(re-exported through `redaction`, `devices`, `source_control`, `vcs`, `issues`, and `crew`).
The crate also builds the `orbyn-confine` binary (`src/bin/orbyn_confine.rs`) for Linux
Landlock/`bwrap` worker confinement.

Before a group calls into another, check that the decision belongs to the group
being called, not the caller.

Three shared capabilities keep their current decision owners:

- [`project::workspace`](src/project/README.md): library lifecycle and project
  boundaries, including coordination with run admission.
- [`tools::claude_skills`](src/tools/README.md): skill discovery for the composer
  and configuration-directory lookup for workflow script display.
- [`browser::remote_images`](src/browser/README.md): remote raster fetch policy
  shared by thread media and browser history icons.

## Known limitations

- Extracted domains (`orbyn-redaction`, `orbyn-devices`, `orbyn-scm`, `orbyn-issues`,
  `orbyn-crew`) enforce one-way crate boundaries at compile time via Cargo, and inside
  `orbyn-core`, `scripts/check_rust_arch.py` (`FORBIDDEN_GROUP_IMPORTS`) blocks `redaction`
  from importing other domain groups, blocks `source_control`, `issues`, `devices`, and
  `vcs` from importing `crew`, `conversation`, `agents`, or `account`, and gives
  `crew`, `agents`, `conversation`, and `plugins` directed forbidden-group lists.
  Remaining groups inside `orbyn-core` (`agents` and `conversation`, for example) are
  still folders and can call each other's `pub` items where the direction is not listed
  as forbidden.
- `app` and `store` are used by nearly every group. They are the crate's assembly and
  persistence owners, not groups of their own. `Core::crew` (`CrewRuntime`) groups Crew's
  runtime fields behind one handle.
- Unit tests stay inside their modules (`mod tests` or a `tests.rs` beside them),
  as Rust expects. Cross-crate behaviour is tested from `crates/orbynd/tests`.
