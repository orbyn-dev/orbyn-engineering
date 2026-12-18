import { useState } from "react";
import type { ProviderConfigPreview } from "../../../../../../generated/ProviderConfigPreview";
import { useDraftValue } from "../../state/providerDrafts";
import type { ConfigMcpEdit } from "./providerConfigMcpUi";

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
  return { preview, setPreview };
}
