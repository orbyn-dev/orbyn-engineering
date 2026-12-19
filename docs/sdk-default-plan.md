# Cursor SDK in the engine host: plan

The Cursor SDK may be used (decision of 2026-11-22), on the condition that Orbyn Engineering is open source for public use. The Claude Agent SDK path was removed by #3793: Claude runs only through its Rust CLI driver, with no SDK/CLI setting, no engine host Claude family, and no `@anthropic-ai/claude-agent-sdk` dependency. Nothing below is built yet unless it says so.

Rules that stay: Orbyn never collects, reads or stores Claude.ai credentials; the `claude` binary is the person's own and is not modified; SDKs are dependencies used as shipped, never copied; any licence or notice file the SDK asks for ships with the app. The written permissions are not copied into the repository.

| Step | What | Status |
| --- | --- | --- |
| 1 | This document and the open-source release checklist: [open-source-release.md](open-source-release.md) | Written |
| 2 | Decision record: Claude runs through its CLI only; Cursor may use its SDK | Decided |
| 3 | `@cursor/sdk` 1.5.5 as an exact-pinned engine-host dependency; its licence text in [engine-host/THIRD_PARTY_NOTICES.md](../engine-host/THIRD_PARTY_NOTICES.md) | Built; the notice ships with step 4 |
| 4 | Packaging: a production `node_modules` with the Cursor SDK in the app resources beside the host binary, loaded by the host from that path (the single-file bundle cannot hold native files); the app carries the notice beside it | Built and checked on macOS arm64 and Windows x64; see `engine-host/README.md` |
| 5 | Core: Claude runs only through the Rust CLI driver; the `claude_engine_path` preference and its cleanup migration, the engine host Claude family, and the Settings/Providers/Composer SDK/CLI toggle are removed (#3793); existing transcripts and saved Crew profiles naming Claude SDK still resume | Built (#3793) |
| 6 | Verification: a real Claude turn on the CLI path through a packaged build is observed; Cursor needs its own key and account and remains to be observed on a real turn | Claude CLI observed 22 November 2026 and 6 December 2026; Windows and some Cursor turns unobserved |
