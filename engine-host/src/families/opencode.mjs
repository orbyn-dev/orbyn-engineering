// OpenCode on the host: the promise client of @opencode/client (MIT, bundled) over `opencode serve`
// of the person's own `opencode` binary (never bundled). One server per distinct confinement, shared
// by that confinement's sessions. Policy stays in Rust: sessions are created asking for everything and
// every ask becomes a `permission` frame. Ideas for server ownership and the event mapping follow T3
// Code's provider-opencode (MIT, Copyright (c) 2026 T3 Tools Inc.); see test/fixtures/NOTICE.
// Beyond turns: models, usage, history, stopTask, background, `background` frames (shells and subagent
// sessions) that hold a run per docs/engine-run-contract.md, and `question` frames from OpenCode forms.
// The README says what ran against a real `opencode` and what did not.

export { parseCompactCommand } from "./shared.mjs";
export { SDK_VERSION, compareSemver, mergeDisableBackgroundCompactionEnv, parseSemver, serverCapabilities, spawnServer } from "./opencode/server.mjs";
export { basicAuthHeader, probeExternalServer } from "./opencode/external.mjs";
export { parseUsageLimits, readUsageLimits } from "./opencode/limits.mjs";
export { buildSessionPermissions, mcpServerConfig, stripTrailingSlash } from "./opencode/mcpSkills.mjs";
export { runOneShot } from "./opencode/textGen.mjs";
export { opencodeFamily } from "./opencode/family.mjs";
