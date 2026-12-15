// Muse Code on the host: the stdio client of @muse-code/sdk (MIT, bundled) over `muse serve` of the
// person's own `muse` binary (never bundled). One `muse serve` per open session, started under the core's
// confinement prefix and environment. Policy stays in Rust: sessions always ask (promptUnmatched, :ask-me)
// and every approval becomes a `permission` frame answered by `respond`, once-only. Ideas for the session
// framing, the approval choices and the run-end rules follow T3 Code's provider-muse (MIT, Copyright (c)
// 2026 T3 Tools Inc.); see test/fixtures/NOTICE. Nothing here has run against a real model turn yet; see the README.

export { parseCompactCommand, resolveWindowsLaunch as museLaunch } from "./shared.mjs";
export { SDK_VERSION, museLimits, museModels, museSubscription, programMissing, verbatimPath } from "./muse/helpers.mjs";
export { museFamily } from "./muse/family.mjs";
