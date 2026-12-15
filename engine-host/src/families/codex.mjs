// Codex on the host: a plain-JS JSON-RPC client for `codex app-server` of the person's own `codex`
// binary (never bundled), one app-server per distinct confinement. The session flow, approvals,
// rollback, token accounting and usage shapes follow T3 Code's effect-codex-app-server client,
// CodexProvider.ts, CodexThreadRevert.ts, CodexTurnTokenUsage.ts, codexUsageLimits.ts,
// CodexMcpElicitation.ts, CodexDeveloperInstructions.ts and CodexAdapterV2.ts (MIT, Copyright (c)
// 2026 T3 Tools Inc., commit 9168ca73d02003557725430b515b44e1551544af); see test/fixtures/NOTICE. Policy stays in Rust: every approval is a
// `permission` frame, every user-input or elicitation question a `question` frame, and this host only
// ever answers once, never for a session. Nothing here has run against a real Codex turn yet; see the
// README.

export { resolveWindowsLaunch as codexLaunch } from "./shared.mjs";
export { SDK_VERSION, mapCodexError, formatCodexModelName, codexModels, codexPlanLabel, codexLimits } from "./codex/errorsAndCatalog.mjs";
export { codexFamily } from "./codex/family.mjs";
