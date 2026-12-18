/** Round-23 PR-B capabilities: per-model Context/Tools only where the provider reports them (Pi, OpenCode native host). */
import type { EngineModels, ModelInfo } from "../../src/api/types.ts";

type CapabilityModel = ModelInfo & { context_window?: number | bigint | null; supports_tools?: boolean | null };

const withoutInput = (model: ModelInfo): ModelInfo => {
  const copy: CapabilityModel = { ...model };
  delete copy.input_modalities;
  return copy;
};

const withCaps = (models: readonly ModelInfo[], caps: Array<{ context?: number; tools?: boolean }>): ModelInfo[] =>
  models.map((model, index) => {
    const cap = caps[index];
    const next: CapabilityModel = { ...model, input_modalities: ["text"] };
    // Generated ModelInfo types context_window as bigint (JSON number on the wire); keep the mock literal value and cast.
    if (cap?.context !== undefined) next.context_window = cap.context as unknown as bigint;
    if (cap?.tools !== undefined) next.supports_tools = cap.tools;
    return next as ModelInfo;
  });

/**
 * `providers-models-capabilities`: Pi reports contextWindow + input (no tools capability; Tools stays not reported);
 * OpenCode native host Work reports context + tools + input. Every other engine reports none of the per-model
 * capabilities, so its context/tools/modalities are absent and the UI reads Unknown / Not reported.
 */
export function withModelCapabilities(lists: Record<string, EngineModels>): Record<string, EngineModels> {
  const out: Record<string, EngineModels> = { ...lists };
  if (lists.pi) out.pi = { ...lists.pi, models: withCaps(lists.pi.models, [{ context: 1_048_576 }, { context: 262_144 }, { context: 1_048_576 }]) };
  if (lists.opencode_work) out.opencode_work = { ...lists.opencode_work, models: withCaps(lists.opencode_work.models, [{ context: 1_048_576, tools: true }, { context: 262_144, tools: false }]) };
  for (const id of ["opencode", "opencode_personal", "codex", "claude", "deepseek", "antigravity"]) {
    const list = lists[id];
    if (list) out[id] = { ...list, models: list.models.map(withoutInput) };
  }
  return out;
}
