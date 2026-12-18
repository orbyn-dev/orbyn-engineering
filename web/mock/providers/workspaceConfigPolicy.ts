/** Round-27 config policy helpers: managed key definitions, closed-key validation and config-edit validation/refusal mapping. */
import type { ConfigEdit } from "../../src/generated/ConfigEdit.ts";
import type { ConfigManagedKey } from "../../src/generated/ConfigManagedKey.ts";
import type { ProviderConfigView } from "../../src/generated/ProviderConfigView.ts";
import { err, type MockResponse } from "../api/types.ts";
import type { Wanted } from "./workspaceConfigOwnership.ts";

export const CODEX_MANAGED_KEYS: ConfigManagedKey[] = [
  { key: "model", label: "Model", allowed: [], editable: true },
  { key: "model_reasoning_effort", label: "Reasoning effort", allowed: [], editable: true },
  { key: "approval_policy", label: "Approval policy", allowed: ["untrusted", "on-request", "never"], editable: true },
  { key: "sandbox_mode", label: "Sandbox mode", allowed: ["read-only", "workspace-write", "danger-full-access"], editable: true },
];


export function wantedFor(view: ProviderConfigView, edits: ConfigEdit[], reset: boolean): Wanted | string {
  const isCodex = view.format === "toml";
  // Round-27: reset removes model/effort/approval/sandbox but preserves a structured permission value.
  const structured = new Set(view.values.filter((value) => value.locked_by === "Codex config.toml" && value.locked_value === "Structured value").map((value) => value.key));
  const wanted: Wanted = reset
    ? view.managed_keys.filter((entry) => !structured.has(entry.key)).map((entry) => ({ key: entry.key, value: null }))
    : edits.map((edit) => ({ key: edit.key, value: edit.value === null ? null : edit.value.trim() }));
  const managed = new Map(view.managed_keys.map((entry) => [entry.key, entry] as const));
  const seen = new Set<string>();
  for (const edit of wanted) {
    const entry = managed.get(edit.key);
    if (!entry) return isCodex ? `Orbyn does not edit \`${edit.key}\` in the Codex profile.` : `${edit.key} is not a managed key for this profile.`;
    if (seen.has(edit.key)) return `\`${edit.key}\` is listed twice.`;
    seen.add(edit.key);
    if (edit.value === "") return `The value for \`${edit.key}\` is empty. Clear the key instead.`;
    const allowed = entry.allowed ?? [];
    if (edit.value !== null && allowed.length > 0 && !allowed.includes(edit.value)) {
      return `${isCodex ? "Codex " : ""}${edit.key} must be one of: ${allowed.join(", ")}.`;
    }
  }
  return wanted;
}

export function policyValidationRefusal(scenario: string, edits: ConfigEdit[]): MockResponse | null {
  if (scenario !== "providers-codex-policy-validation") return null;
  if (edits.some((edit) => edit.key === "approval_policy")) return err(400, "invalid_input", "Codex approval_policy must be one of: untrusted, on-request, never.");
  if (edits.some((edit) => edit.key === "sandbox_mode")) return err(400, "invalid_input", "Codex sandbox_mode must be one of: read-only, workspace-write, danger-full-access.");
  return null;
}
