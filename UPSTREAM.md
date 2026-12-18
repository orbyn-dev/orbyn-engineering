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
| [deepseek-ai/deepseek-harness](https://github.com/deepseek-ai/deepseek-harness) (`@deepseek-ai/dsh`, tag `dsh-v0.3.0-rc.4` = commit `22a53e17f6b4c38096bfa655da76c46f2f9887b3`; built from source at that commit with pnpm 11.28.5 and Node 26.13.1, no local patches; the app's `deepseek/` resources carry the built runtime, its required ACP modules, the Node executable, the MIT `LICENSE`, upstream `THIRD_PARTY_NOTICES.md`, Node's `LICENSE` and `NOTICE.md`) | MIT; third-party dependencies per the shipped `THIRD_PARTY_NOTICES.md` | [scripts/deepseek-pin.json](scripts/deepseek-pin.json) |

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
- **DeepSeek Harness.** It is the one agent runtime Orbyn ships, and the only runtime
  for the built-in DeepSeek provider: Orbyn never looks for `dsh` on `PATH`, does not
  inspect another installation and never falls back to a global CLI. The pin, checksums,
  tool versions and patch digests live in [scripts/deepseek-pin.json](scripts/deepseek-pin.json);
  `dsh-v0.3.0-rc.4` is the shipped candidate and the production pin is recorded separately
  when it is qualified. During release preparation run
  `node scripts/deepseek/check-upstream.mjs`; a version change is a reviewed change to
  the pin, built with `node scripts/deepseek/build-runtime.mjs` on each target platform
  (macOS arm64 and Windows x64; native packages are per-platform), verified with
  `node scripts/deepseek/verify-runtime.mjs --dir <stage> --smoke` against the staged folder, and
  shipped in the app package. Last upstream recheck (18 Dec 2026): the latest upstream tag is
  `dsh-v0.3.0-rc.4` (`22a53e17f6b4c38096bfa655da76c46f2f9887b3`, 17 Dec 2026) and `master` is
  `9e7a0955611d0ce6ad198b8b750cbb90ee1d120b` (both 17 Dec 2026); the shipped candidate pin is
  `dsh-v0.3.0-rc.4`, and `scripts/deepseek-pin.json` records those recheck refs and dates in
  its `upstreamCheck` block. The rc.4 diff changes only package versions (450
  `package.json` bumps) and the optional Bash `description` backport (Bash tool/terminal-card
  model, READMEs, tests and a session snapshot whose arguments only changed; v4 format intact;
  12 non-package files); no toolchain, lockfile, telemetry/privacy, persistence-format or
  native-dependency changes. Master was re-reviewed on 18 Dec 2026 at `9e7a0955…` (73 commits,
  58 non-merge; 2,456 files, +30,570/−45,958 past the round-24-reviewed `d87fa15e…`): most of
  the delta is non-behavioral (module-comment scan, rc.4 sync/package bumps, snapshots/docs/tests).
  Master-only and deferred: **ACP-visible** — base `cordis.patch.yml` drops the `workflow-ptc`
  and `tool-workflow` rows and the system prompt loses `workflow`/`ralph`; old logs keep
  `tool-workflow/*` via `retired-events.ts`, while the ACP bridge and `acp-app/cordis.patch.yml`
  are unchanged (ACP packages only version bumps; ACP snapshots change prompt/tool rows only).
  Base SHA-256 is `c05381db…` at `d87fa15e…` and `7720af1f…` at `9e7a0955…` (rc.3 and rc.4
  share `846fdee7…`; git blob SHA-1 `66231d94…`→`d137ce7a…`), because `base` is included in
  the ACP profile. **Non-ACP:** exec-host allowed-hosts policy and remote workspaces (new
  experimental `dsh-exec-host-policy`, not in base/ACP, local-only default; upgrade guides),
  connectors MCP import (optional UI), plugin-manager/client UI, remote `@` refs, Host/Client
  TypeScript project refactor, `llm-pi-ai` comment/metadata only, lockfile workspace-link
  churn (+197/−519; added `exec-host-policy`, removed workflow/Ralph; no external runtime deps
  observed), and the `session/page`→`session/events` Remote API change (web/SDK/LiveShare; not
  ACP). No ACP bridge, `compaction/*` row, session format v4, persistence schema,
  auth/credential/sandbox-policy or telemetry-default change; none blocks rc.4, but moving past
  rc.4 or stable needs the ACP workflow-removal + retired-workflow/compaction rehearsal,
  remote-workspace/exec-host policy guard, overlay re-check and clean master builds.
  **Privacy overlay.** Orbyn launches the runtime with `--profile acp --patch <data-dir>/deepseek/privacy.patch.yml`.
  The overlay is Orbyn-owned, written on every resolve/preflight (atomic, read back, and
  rewritten when missing or altered), and Orbyn fails closed rather than launching without it.
  It disables upstream's default-on `session-log-deepseek` upload (`enabled: false`) and
  `session-telemetry-otel` (`disabled: true`); the shipped ACP profile is otherwise intact, and
  `DSH_TELEMETRY_DISABLED` is not relied on (at rc.4 it covers OTel only). Master (already at
  `d87fa15e…`, not new in the 73-commit delta) moves the base telemetry mode to static
  `FEEDBACK_ONLY` with launcher-applied `DSH_TELEMETRY_MODE` and adds product analytics outside
  the ACP profile; the base telemetry rows/ids (`session-log-deepseek`,
  `session-telemetry-otel`) are unchanged, so the overlay still applies and must be re-checked
  before moving past rc.4. The overlay sits
  outside the profile snapshot, so rollback and profile cleanup never remove or restore it.
  **Compaction counts.** DSH logs `compaction/summary` and `compaction/prune` only to its
  local session log under `$DSH_HOME/sessions`; the ACP bridge forwards no compaction
  events or counts (rc.4 and master map only assistant messages, tool calls/results and
  usage). `coveredItems` is the exact `shadowedSeqs.length` and `coveredTokens` is DSH's
  heuristic `shadowedTokenCount` (estimated, not provider-reported); Orbyn reads those
  counts/metadata read-only from the local log for the run session, never over ACP and
  never copying summary content. Explain labels the rows as read from the DSH local
  session log and not forwarded over ACP.
  The runtime's own data lives in Orbyn's data folder under
  `deepseek/dsh-home`, isolated from any `~/.dsh`. Never pull a moving branch at app
  startup. The source archive and lockfile checksums are re-verified with
  `node scripts/deepseek/verify-pin.mjs --source <clone>`.
  **Consumer dependency lock.** The runtime's external npm graph (the transitive
  dependencies of the packed local packages, not just the upstream lockfile) is pinned by
  committed per-OS lockfiles in scripts/deepseek/locks/README.md: consumer-darwin.yaml.gz
  for macOS arm64/x64 and consumer-win32.yaml.gz for Windows x64/arm64, with the
  decompressed sha256 expected for each of the four build targets in
  scripts/deepseek-pin.json (consumerLocks). External package integrities stay pinned;
  integrities for the local file:../pack-* tarballs are stripped because those tarballs
  carry host-specific generated type maps (pruned before staging), and local packages are
  verified by the runtime manifest instead. The build checks the committed lock against the
  pin before packing, copies it into the consumer and runs
  `pnpm install --frozen-lockfile`; a missing, unnormalised or mismatched lock fails the build,
  and a registry publish cannot change the runtime without a reviewed lock refresh. Refresh
  with `--update-consumer-lock` on macOS and Windows (see the locks README); verify with
  `node scripts/deepseek/consumer/lock.mjs --check` (also run by `verify-pin.mjs`).
  **Build and stage.** On a host of the target platform with Node 26.13.1, pnpm 11.28.5
  and network access for the consumer install:
  `node scripts/deepseek/build-runtime.mjs --source-repo <clone at the pin> --out build/deepseek-runtime/<target> --node <node> --node-license <node LICENSE> --pnpm <pnpm> --archive <tgz>`.
  It runs `pnpm install --frozen-lockfile`, `pnpm run build:official`, validates
  `pnpm dsh --profile acp` from the built checkout, packs the dsh and vendor release
  families, installs the local closure into a throwaway consumer from the committed consumer
  lock with `--frozen-lockfile` and pnpm's hoisted linker, prunes type maps/sources/docs from
  `app/node_modules`, stages the bundled Node
  executable and notices, writes `runtime-packages.json` (the installed package/license
  inventory, the source of the runtime SBOM), `runtime.json` and `runtime.files.sha256`, then runs the
  packaged entry by absolute path in a clean environment. `prepare-bundle.mjs` reads
  `DEEPSEEK_RUNTIME_DIR` (default `build/deepseek-runtime/<target>`) and copies it to
  `build/deepseek`; release packaging must set `ORBYN_REQUIRE_DEEPSEEK=1` so a package
  cannot ship without it. `release.yml` builds and stages the runtime per matrix target on
  a matching runner (macOS arm64/x64, Windows x64/arm64), runs the release checks,
  requires the runtime in staging, CLI packing and release evidence, and adds the CycloneDX
  runtime SBOM (`deepseek-runtime.cdx.json` plus the merged `sbom.cdx.json`). No Windows
  leg has run yet with the bundled runtime: build it on Windows with the same command, the Node 26.13.1
  distribution for that architecture and `pnpm` on PATH (the build resolves pnpm through
  `cmd.exe` on Windows). On macOS,
  the release signer signs the staged `deepseek/node/bin/node` with the engine host's V8
  entitlements and the native modules beside it with none; `check-macos-entitlements.sh`
  checks the same rule. Release checks on a staged folder or an app bundle:
  `node scripts/deepseek/release-checks.mjs --runtime <stage> --label <local-verified|remote-verified>`;
  they include `runtime-sbom`, which cross-checks `runtime-packages.json` against the pin,
  the stage manifest and a generated CycloneDX inventory.
- **`sem`.** Update the pinned tag and commit SHA in `UPSTREAM.md` and
  `web/scripts/third-party-notices.mjs`, and verify `sem-cloud-client` stays
  excluded.
