/** Round-28 Codex config fixture (model/effort/permissions + MCP names/transports only; write-only connection values never in a view). */
import { BASE_NOTES, OWNERSHIP_NO_LOCAL, OWNERSHIP_SHARED, baseCodex, type OwnershipConfigView } from "./workspaceConfigOwnership.ts";

export function codexConfig(id: string): OwnershipConfigView {
  return {
    ...baseCodex(id),
    // W10: the base Codex engine reads the shared Codex config; a fallback is also shared.
    shared: true,
    shared_warning: OWNERSHIP_SHARED,
    notes: [...BASE_NOTES, OWNERSHIP_NO_LOCAL],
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


