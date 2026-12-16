# Tools

What a running agent can call: Orbyn's per-run MCP server, its tools and the skills library.

| Module | Owns |
| --- | --- |
| `mcp` | The per-run MCP server behind a random per-run token |
| `mcp::tools` | Orbyn's own tools for a running agent: the lookups and argument helpers (`mod.rs`), the tool table (`definitions`), running a tool behind the gate (`dispatch`), and the bounds and checks for the guide, project, page and render tools (`guide`, `project`, `preview`, `render`) |
| `mcp::apps` | MCP Apps: a tool's `ui://` page shown beside its row |
| `mcp::code` | Code Mode (`orbyn_code_search`, `orbyn_code_describe`, `orbyn_code_run`) running multi-tool scripts inside `orbyn-code-sandbox` behind `CoreConfig::code_mode` |
| `mcp::flight` | The cap and single-flight on an app's tool-info read: a few engine sessions at once, identical concurrent reads share one, nothing kept |
| `output_reduction` | Marked, deterministic reduction of a long diagnostic tool result where Orbyn controls context: keeps beginning, end, error markers and exit status, states original digest/size and whether an authorized original is retained, and replays identically |
| `skills` | Skills read in place from the workspace library |
| `skills_index` | The local metadata index of library and device skills (origin, identity, paths, description/body/referenced-file digests), change detection, atomic snapshot publication and the bounded ranked, paginated discovery page |
| `skills_pin` | Versioned skill identity pinned per attempt (origin, path, body and referenced-file digests), in-memory pins by run, refusal reasons, and the served-bytes receipt (original vs delivered digests/bytes and truncation) |
| `skills_refresh` | Pinned skill library revisions: fetch/copy into staging, validate the catalog, every SKILL.md and reference files (hashes, caps, links, traversal), deduplicate concurrent refreshes, publish atomically, keep current/pinned/recent revisions and prune the rest, re-validate cached revisions, and recover stale stages; workspace updates, snapshot upgrades and rollbacks publish through it (rollback publishes before resetting and restores the prior pointer on failure), `SkillService` and project-run prompts/native discovery read the current revision, pins keep the generation they started on, and it falls back to the workspace library |
| `local_skills` | The device-local skills area an approved Crew proposal writes into: one folder per skill slug, a `SKILL.md` with front matter and its own revision, written atomically, delivered through the MCP skills tools only |
| `claude_skills` | Claude Code's own skills, where its CLI reads them |
| `inspect_artifact` | Bounded, read-only local artifact metadata inspection for one person-selected regular file (format, architectures, unverified signing header presence) |
| `pi_skills` | Pi's own skills (`$PI_CODING_AGENT_DIR/skills`, `~/.agents/skills`, trusted checkout `.pi/skills` / `.agents/skills`) discovered for the composer |
| `security_review` | Explicit, person-only private security review over selected redacted changed files, stored in owner-only local tables separate from shared Activity, Memory, threads, runs and search |
| `workflow_scripts` | The script a Claude Code workflow runs, for display |

The old paths `tools::mcp_tools` and `tools::mcp_apps` still resolve as aliases in `mod.rs`. Tests of the tools sit in `mcp/tools/tests.rs`.

## Stack budget

A tool call's debug-build cost is frames, not future payloads: the payloads on the device path
(`McpService::handle` 16 KiB, the device `act`/`list` futures 38 KiB) are small, while an
unoptimized build keeps every frame of the chain live at once. Measured on a 2 MiB test thread,
`orbyn_device_screenshot` through the transport needs about 1.4 MiB; before the device tools were
taken out of `run_orbyn_tool`'s match it needed about 1.8 MiB, and awaiting the device call
unboxed overflowed the thread. `run_orbyn_tool`'s frame is about 450 KiB here because its match
holds every arm's locals, so `call_orbyn_tool` dispatches the device tools through
`run_device_tool` before that frame exists (#1515). The device tool tests call through
`McpService::handle`, so a change that deepens the chain fails them instead of passing quietly;
re-measure with
`cargo test -p orbyn-core --lib -- tools::mcp::tools::tests::the_device_screenshot_succeeds_through_the_mcp_transport`.

`claude_skills` discovers Claude Code skill names and resolves its configuration
directory. The conversation composer uses discovery, and `workflow_scripts` uses
the configuration directory to locate scripts. The Claude-specific format does
not make this part of engine session lifecycle.

The crate's [group table](../../README.md#groups) lists every group.
