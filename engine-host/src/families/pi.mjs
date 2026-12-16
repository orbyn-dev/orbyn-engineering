// Pi on the host: a plain-JS client for `pi --mode rpc` of the person's own `pi` binary (never bundled), one process per open
// session. Pi speaks its own newline-delimited JSON RPC (not ACP): commands go in as `{type, id?, ...}`, `response` records
// answer them by id, and every other record is a Pi event. The command set, the run-end rules (`agent_settled` plus an idle
// probe), the steer and abort sequence, compaction and the fork used for rollback follow T3 Code's provider-pi
// (packages/provider-pi/src/server/{adapter,rpc,commands,mcpInjection}.ts; MIT, Copyright (c) 2026 T3 Tools Inc., commit
// 9168ca73d02003557725430b515b44e1551544af); see test/fixtures/NOTICE.
//
// Pi has NO approval gate of its own. T3 adds one by injecting an extension of its own (`--extension`, a permission hook over
// `ctx.ui.confirm`) and driving Pi's built-in tools through it. This host writes no extension and approves nothing, so a Pi session
// runs its tools unattended inside whatever confinement the core puts around the process; there are no `permission` frames from
// this family. Pi extension dialogs (select, confirm, input, editor) are answered `cancelled`. The core must not offer a Supervised
// mode for this family.
//
// Extensions: Pi runs an extension with the person's full rights, so the host loads at most ONE: the file the core names in
// `options.extensionPath` with the sha-256 it expects in `options.extensionSha256` (Orbyn's own, written into its data folder). The
// file is hashed immediately before every launch (open, models, fork) and before a rollback; a missing or changed file is
// `PiExtensionTampered`, and any other `--extension`/`-e` (another path, a second one, a relative path, a symlink that resolves
// elsewhere, or any at all when none is named) is `PiExtensionRefused`. Pi gets the resolved path. The bearer the extension uses
// reaches Pi through the process environment the core allows, never argv, a file or a frame. Pi reads the file after the hash was
// checked, so a swap inside that gap is not caught here; the core's data folder is the boundary for that.

export { resolveWindowsLaunch as piLaunch } from "./shared.mjs";
export {
  SDK_VERSION,
  PI_ARGUMENTS_WITHOUT_VALUES,
  checkLaunchArgs,
  verifyLaunch,
  EXTENSION_ENDPOINT_FILE_ENV,
  RUNTIME_MODE_ENV,
  T3_RUNTIME_MODE_ENV,
  EXTENSION_PATH_ENV,
  normalizeRuntimeMode,
  parseCompactCommand,
} from "./pi/launch.mjs";
export { resolveModelSlug, piModels, recordFramer, defaultSpawn } from "./pi/protocol.mjs";
export { runPiOneShot } from "./pi/oneShot.mjs";
export { piFamily } from "./pi/family.mjs";
