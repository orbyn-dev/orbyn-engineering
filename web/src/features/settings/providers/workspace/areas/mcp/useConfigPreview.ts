import { useState } from "react";
import type { ProviderConfigPreview } from "../../../../../../generated/ProviderConfigPreview";
import { useDraftValue } from "../../state/providerDrafts";
import type { ConfigMcpEdit } from "./providerConfigMcpUi";

/** Drops only the exact MCP edit objects included in an acknowledged write, preserving any newer edits. */
export function withoutAcknowledgedMcpEdits(
  current: readonly ConfigMcpEdit[],
  acknowledged: readonly ConfigMcpEdit[],
): ConfigMcpEdit[] {
  if (current === acknowledged) return [];
  if (acknowledged.length === 0) return [...current];
  const acked = new Set(acknowledged);
  return current.filter((item) => !acked.has(item));
}

/** Drops only draft keys whose current values still match the acknowledged write snapshot. */
export function withoutAcknowledgedDrafts(
  current: Record<string, string>,
  acknowledged: Record<string, string>,
): Record<string, string> {
  if (current === acknowledged) return {};
  const remaining: Record<string, string> = {};
  for (const [key, value] of Object.entries(current)) {
    if (!Object.hasOwn(acknowledged, key) || acknowledged[key] !== value) {
      remaining[key] = value;
    }
  }
  return remaining;
}

export function useConfigPreview(slot: string, mcpEdits: ConfigMcpEdit[]) {
  const [storedPreview, storePreview] = useDraftValue<ProviderConfigPreview | null>(`${slot}:preview`, null);
  // Write-only MCP fields never enter the shared draft cache. Their preview must
  // expire with the exact in-memory edit list it was prepared against.
  const [mcpPreview, setMcpPreview] = useState<{ slot: string; inputs: ConfigMcpEdit[]; result: ProviderConfigPreview } | null>(null);
  const preview = mcpPreview?.slot === slot && mcpPreview.inputs === mcpEdits ? mcpPreview.result : storedPreview;
  const setPreview = (result: ProviderConfigPreview | null, inputs = mcpEdits) => {
    const transient = result && inputs.length > 0 ? { slot, inputs, result } : null;
    setMcpPreview(transient);
    storePreview(transient ? null : result);
  };
  const clearAcknowledgedPreview = (acknowledged: ProviderConfigPreview) => {
    setMcpPreview((current) => (current?.result === acknowledged ? null : current));
    storePreview((current) => (current === acknowledged ? null : current));
  };
  return { preview, setPreview, clearAcknowledgedPreview };
}
