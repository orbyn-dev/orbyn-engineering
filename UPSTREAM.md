# Upstream

Orbyn Engineering is original code. This file lists the outside programs,
protocols and packages the app runs, implements or ships, with their licenses, and
how we keep each one current.

## Protocols we implement

| Protocol | Source | Where |
| --- | --- | --- |
| AG-UI 1.0 event names | [ag-ui-protocol/ag-ui](https://github.com/ag-ui-protocol/ag-ui), MIT | The event stream, and the AG-UI driver that also connects OpenBot. |
| Agent Client Protocol | [agentclientprotocol.com](https://agentclientprotocol.com) | The ACP driver and the ACP agent registry. |
| Model Context Protocol | [modelcontextprotocol.io](https://modelcontextprotocol.io) | The per-run MCP server, `orbyn_engineering`. |

## Programs we run but do not ship

The app starts these as separate, unmodified programs that you install yourself.
Each keeps its own login and license.

| Program | Used for |
| --- | --- |
| [Claude Code](https://github.com/anthropics/claude-code) CLI | The Claude driver (`stream-json`) and `engine-host` Claude family (via `@anthropic-ai/claude-agent-sdk`). |
| [Codex](https://github.com/openai/codex) CLI | The Codex driver and `engine-host` Codex family, through `codex app-server`. |
| OpenCode, Muse, Pi and `kiro-cli` | Run as external CLIs through `engine-host` families (`opencode`, `muse`, `pi`, and `acp` for `kiro-cli` when enabled). |
| [Gemini CLI](https://github.com/google-gemini/gemini-cli) (`@google/gemini-cli`), Apache-2.0 | First-class ACP CLI (`gemini --acp`) through the ACP driver and `engine-host` ACP family (`gemini`), keeping its own Google login with no Orbyn credential storage or `GEMINI_HOME` override. |
| [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness) (`@deepseek-ai/dsh`, MIT) | First-class external ACP CLI (`dsh --profile acp`) through the ACP driver and `engine-host` ACP family (`deepseek`), keeping its own login and `DSH_HOME`; Orbyn stores its built-in `DEEPSEEK_API_KEY` in the OS keychain only. Install with `npm install -g --ignore-scripts @deepseek-ai/dsh`. |
| ACP and AG-UI agents, such as [OpenBot](https://github.com/CopilotKit/openbot) | Any agent you add as a provider instance. |
| [agent-desktop](https://github.com/vercel-labs/agent-desktop), Apache-2.0 | The optional computer gateway, when it is on your `PATH` or set in `ORBYN_AGENT_DESKTOP`. |
| `agent-device` (optional) | Optional device automation CLI installed via `POST /api/devices/tools/agent-device/install`. |
| `bubblewrap` (`bwrap`) | Linux worker and escape-proof confinement fallback when Landlock cannot enforce a rule. |
| Git and GitHub CLI | Source control and pull requests. |

## What we ship

| Component | License | Pinned in |
| --- | --- | --- |
| [orbyn-fullstack-skills](https://github.com/orbyn-dev/orbyn-fullstack-skills) snapshot | MIT, with its `LICENSE` inside and beside the bundle | [scripts/library.lock](scripts/library.lock) |
| Rust crates | Their own licenses | `Cargo.lock`, `desktop/src-tauri/Cargo.lock` |
| npm packages (`web`, `desktop`) | Their own licenses; see [web/NOTICE](web/NOTICE) | `web/package-lock.json`, `desktop/package-lock.json` |
| `engine-host` npm packages (including `@anthropic-ai/claude-agent-sdk`, `@cursor/sdk`) | Their own licenses; see [engine-host/THIRD_PARTY_NOTICES.md](engine-host/THIRD_PARTY_NOTICES.md) | `engine-host/package.json`, `engine-host/package-lock.json` |
| [Ataraxy-Labs/sem](https://github.com/Ataraxy-Labs/sem) (`v0.30.1`, commit `036dde8e9cbeb2e9a835a87558f9ec306415a9bf`; bundled local-only semantic VCS helper binary strictly excluding `sem-cloud-client`, invoked 100% offline with `SEM_NO_NETWORK=1`, `SEM_NO_TELEMETRY=1`, `DO_NOT_TRACK=1`) | MIT OR Apache-2.0 | `UPSTREAM.md`, [web/scripts/third-party-notices.mjs](web/scripts/third-party-notices.mjs) |
| [rokartur/rscode](https://github.com/rokartur/rscode) (pinned reference commit `1a82b327c26ce46cacb1a2ed9abfacde41ff2999`; opt-in GPUI desktop host shell beside `desktop/src-tauri`, derived from VS Code 1.150.0 and `gpui-fast`, zero GPL) | Apache-2.0 (RSCode, `gpui-fast`) and MIT (VS Code 1.150.0); see [desktop/src-gpui/NOTICE.txt](desktop/src-gpui/NOTICE.txt) | `UPSTREAM.md`, [desktop/src-gpui/NOTICE.txt](desktop/src-gpui/NOTICE.txt) |

## Keeping up

- **The skills library.** Change the commit in `scripts/library.lock` to a merged
  library commit. Start the service on a fresh data folder with the new bundle and
  confirm it provisions with no problem. Label the pull request `area: library`.
  In the app, an update or snapshot upgrade validates the target commit (catalog,
  every `SKILL.md`, reference files, hashes and caps) and publishes it as a skill
  library revision before moving the live root; a bad or incomplete target is
  refused with the previous revision kept. Rollback publishes the target before
  resetting and restores the prior pointer if the reset fails, and old revisions
  are pruned to the current revision, a small recent set and active pins. See
  [docs/architecture.md](docs/architecture.md) (`Validated library revisions`,
  `Update and upgrade wiring`).
- **Engines.** Users update their engines from the app. When an engine changes its
  protocol, fix the driver and name the engine version you tested in the pull
  request, with the engine label.
- **Protocols.** When a protocol publishes a new version, update the driver and
  this table in the same pull request.
- **Dependencies.** Dependabot handles these; see
  [CONTRIBUTING.md](CONTRIBUTING.md#dependencies).
- **DeepSeek Harness.** DeepSeek Harness is an external ACP CLI, not a bundled runtime:
  Orbyn discovers `dsh` on `PATH` or through the executable override, offers
  `npm install -g --ignore-scripts @deepseek-ai/dsh` and its upstream page when missing,
  and ships no DeepSeek pin, Node executable, runtime SBOM, profile, privacy overlay or
  signing rule. Launches pass `DSH_TELEMETRY_DISABLED=1` and authoritative
  `DSH_PERMISSION_MODE`, and can inject the built-in `DEEPSEEK_API_KEY` keychain key.
  The adapter baseline is DeepSeek Harness 0.3.0-rc.4; re-check the ACP surface against
  the installed CLI when updating the driver and keep the upstream repository link current.
- **`sem`.** Update the pinned tag and commit SHA in `UPSTREAM.md` and
  `web/scripts/third-party-notices.mjs`, and verify `sem-cloud-client` stays
  excluded.
