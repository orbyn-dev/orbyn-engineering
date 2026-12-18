/** Round-28 Codex config fixture (model/effort/permissions + MCP names/transports only; write-only connection values never in a view). */
import { OWNERSHIP_NO_LOCAL, OWNERSHIP_SHARED, type OwnershipConfigView } from "./workspaceConfigOwnership.ts";
import { CODEX_MANAGED_KEYS } from "./workspaceConfigPolicy.ts";

export function codexConfig(id: string): OwnershipConfigView {
  return {
    engine: id,
    supported: true,
    // W10: the base Codex engine reads the shared Codex config; a fallback is also shared.
    shared: true,
    shared_warning: OWNERSHIP_SHARED,
    read_only: false,
    format: "toml",
    path: "~/.codex/config.toml",
    exists: true,
    generation: "sha256:codex-7f3a",
    active_profile: "work",
    managed_keys: CODEX_MANAGED_KEYS,
    values: [
      {
        key: "model",
        effective: "gpt-6-mini",
        effective_source: "harness_profile_named",
        orbyn_default: "gpt-6-astra",
        profile: "gpt-6-mini",
        profile_base: "gpt-6-astra",
        overridden: [{ value: "gpt-6-astra", source: "harness_profile" }],
      },
      {
        key: "model_reasoning_effort",
        effective: "medium",
        effective_source: "harness_profile",
        orbyn_default: "medium",
        profile: "medium",
        profile_base: "medium",
      },
      { key: "approval_policy", effective: "on-request", effective_source: "harness_profile_named", profile: "on-request", profile_base: "untrusted", overridden: [{ value: "untrusted", source: "harness_profile" }] },
      { key: "sandbox_mode", effective: "workspace-write", effective_source: "harness_profile_named", profile: "workspace-write", profile_base: "read-only", overridden: [{ value: "read-only", source: "harness_profile" }] },
    ],
    mcp: { servers: [{ name: "filesystem", transport: "stdio" }, { name: "linear", transport: "stdio" }, { name: "notion", transport: "http" }], server_count: 3, editable: true, structured: false },
    preserved_fields: 2,
    applies: "restart",
    notes: [
      "The active profile `work` overrides base values; an edit goes to whichever sets the key.",
      "Comments and unknown fields are preserved. Other Codex configuration, including environment variables, is not shown.",
      OWNERSHIP_NO_LOCAL,
    ],
  };
}
/** The profile bytes the seeded snapshot holds: model gpt-6-astra and effort high, restored over generation sha256:codex-9e4b. */
export function priorCodexConfig(id: string): OwnershipConfigView {
  const view = codexConfig(id);
  return {
    ...view,
    generation: "sha256:codex-9e4b",
    values: [
      { key: "model", effective: "gpt-6-astra", effective_source: "harness_profile_named", orbyn_default: "gpt-6-astra", profile: "gpt-6-astra", profile_base: "gpt-6-astra" },
      { key: "model_reasoning_effort", effective: "high", effective_source: "harness_profile", orbyn_default: "medium", profile: "high", profile_base: "high" },
      { key: "approval_policy", effective: "untrusted", effective_source: "harness_profile_named", profile: "untrusted", profile_base: "untrusted" },
      { key: "sandbox_mode", effective: "read-only", effective_source: "harness_profile_named", profile: "read-only", profile_base: "read-only" },
    ],
    mcp: { servers: [{ name: "filesystem", transport: "stdio" }, { name: "legacy", transport: "http" }], server_count: 2, editable: true, structured: false },
  };
}


