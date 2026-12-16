// Muse Code on the host: the stdio client of @muse-code/sdk (MIT, bundled) over `muse serve` of the
// person's own `muse` binary (never bundled). One `muse serve` per open session, started under the core's
// confinement prefix and environment. Ideas for the session framing, approval profiles, MCP injection,
// attachments, oneShot text generation, and run-end rules follow T3 Code's provider-muse (MIT, Copyright (c)
// 2026 T3 Tools Inc.); see test/fixtures/NOTICE.

export { parseCompactCommand, resolveWindowsLaunch as museLaunch } from "./shared.mjs";
export {
  SDK_VERSION,
  buildMuseMcpConfig,
  buildMuseTurnInput,
  detectImageMimeType,
  museApprovalMode,
  museInitializeParams,
  museLimits,
  museModels,
  musePermissionProfile,
  museServeArgs,
  museSubscription,
  normalizeMuseMode,
  programMissing,
  verbatimPath,
} from "./muse/helpers.mjs";
export { spawnMuseWithLifecycle, startMuseProcess } from "./muse/lifecycle.mjs";
export { runMuseOneShot } from "./muse/textGen.mjs";
export { museFamily } from "./muse/family.mjs";
