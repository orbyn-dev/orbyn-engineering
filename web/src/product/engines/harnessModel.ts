import type { ManagedProviderProfile, VerificationState } from "../../api/endpoints/harness";
import type { ModelInfo } from "../../api/types";
import { resolveProviderBrand, type ProviderBrand } from "../ui/ProviderLogo";

export const ORBYN_HARNESS_ENGINE_ID = "orbyn-harness";

export function isOrbynHarnessEngine(engineId: string | null | undefined): boolean {
  return engineId === ORBYN_HARNESS_ENGINE_ID;
}

export interface ParsedHarnessModel {
  profileId: string | null;
  profileName: string | null;
  modelName: string;
  brand: ProviderBrand;
  detail: string | null;
}

function brandFromModelName(name: string): ProviderBrand {
  const direct = resolveProviderBrand(name);
  if (direct !== "custom") return direct;
  const lower = name.trim().toLowerCase();
  if (/^(?:gpt[-.]|o[134](?:-|$)|chatgpt)/.test(lower)) return "codex";
  if (/^claude/.test(lower)) return "claude";
  if (/^gemini/.test(lower)) return "gemini";
  if (/^deepseek/.test(lower)) return "deepseek";
  if (/^llama|^codestral|^phi/.test(lower)) return "ollama";
  return "custom";
}

export function resolveHarnessModelBrand(
  profileName: string | null,
  profileId: string | null,
  modelName: string,
): ProviderBrand {
  for (const candidate of [profileName, profileId]) {
    if (!candidate) continue;
    const brand = resolveProviderBrand(candidate);
    if (brand !== "custom") return brand;
  }
  return brandFromModelName(modelName);
}

/**
 * Splits a `orbyn-harness` model entry (`id: "{profile_id}:{model_id}"`, `label: "{profile_name} · {model_id}"`)
 * into clean display parts and an official vendor `<ProviderLogo />` brand without exposing raw engine IDs.
 */
export function parseHarnessModel(
  model: Pick<ModelInfo, "id" | "label" | "description" | "supports_tools">,
): ParsedHarnessModel {
  const rawLabel = (model.label || model.id).trim();
  const sep = rawLabel.lastIndexOf(" · ");
  let profileName: string | null = null;
  let modelName = rawLabel;
  let profileId: string | null = null;

  if (sep > 0) {
    const left = rawLabel.slice(0, sep).trim();
    const right = rawLabel.slice(sep + 3).trim();
    if (left && right) {
      profileName = left;
      modelName = right;
      const suffix = `:${right}`;
      if (model.id.endsWith(suffix) && model.id.length > suffix.length) {
        profileId = model.id.slice(0, -suffix.length);
      } else {
        const colon = model.id.indexOf(":");
        if (colon > 0) profileId = model.id.slice(0, colon);
      }
    }
  }

  const brand = resolveHarnessModelBrand(profileName, profileId, modelName);

  const rawDesc = model.description?.trim() ?? "";
  let detail: string | null = null;
  if (model.supports_tools === true) {
    detail = "Coding tools verified";
  } else if (model.supports_tools === false) {
    detail = "Text-only · verify coding tools";
  } else if (rawDesc && rawDesc !== profileName && rawDesc !== modelName) {
    detail = rawDesc;
  }

  return { profileId, profileName, modelName, brand, detail };
}

/** Extracts `profile_id` and `model_id` from a thread's `"{profile_id}:{model_id}"` selection when matched against known profiles. */
export function splitHarnessModelRef(
  rawModel: string | null | undefined,
  profileIds: readonly string[],
): { profileId: string | null; modelId: string | null } {
  const trimmed = rawModel?.trim() ?? "";
  if (!trimmed) return { profileId: null, modelId: null };
  for (const id of profileIds) {
    const prefix = `${id}:`;
    if (trimmed.startsWith(prefix) && trimmed.length > prefix.length) {
      return { profileId: id, modelId: trimmed.slice(prefix.length) };
    }
  }
  return { profileId: null, modelId: trimmed };
}

export function harnessModelProof(profile: ManagedProviderProfile, model: string): { verification: VerificationState; tools: boolean; unsupported: boolean } {
  const usable = !profile.credential_revoked && profile.verification !== "restricted" &&
    (profile.auth_mode === "none_local_trusted" || profile.has_credential === true);
  const enabled = model === profile.model_id || profile.allowed_models.includes(model);
  const entry = profile.model_evidence?.[model];
  const evidence = entry?.revision === profile.revision ? entry : undefined;
  const state = profile.credential_revoked || profile.verification === "restricted" ? "restricted"
    : !usable || !enabled ? "configured" : model === profile.model_id ? profile.verification : evidence?.verification ?? "configured";
  const settings = profile.model_settings?.[model];
  const unsupported = settings?.detected?.supports_tools === false || settings?.overrides?.supports_tools === false;
  const tools = usable && !unsupported && state === "tools_verified" &&
    (model === profile.model_id ? profile.tools_permitted : evidence?.capabilities.observed_tools === true);
  const verification = state === "tools_verified" && !tools ? "text_verified" : state;
  return { verification, tools, unsupported };
}
