// Config options and models (T3 runtimeModel.ts / sessionConfig.ts, in the host's Muse shape).

import { acpAgentHooks } from "../acpAgents.mjs";
import { isRecord, text } from "./process.mjs";

export function flattenSelectChoices(options) {
  if (!Array.isArray(options)) return [];
  return options.flatMap((candidate) => {
    if (!isRecord(candidate)) return [];
    if (typeof candidate.value === "string") return [candidate];
    return Array.isArray(candidate.options) ? candidate.options.filter((entry) => isRecord(entry) && typeof entry.value === "string") : [];
  });
}

export function findModelConfigOption(configOptions, hooks) {
  if (!Array.isArray(configOptions)) return undefined;
  const preferredId = text(hooks?.configIds?.model);
  if (preferredId !== undefined) {
    const byId = configOptions.find((option) => option?.id === preferredId && option.type === "select");
    if (byId !== undefined) return byId;
  }
  return configOptions.find((option) => option?.category === "model" && option.type === "select" && typeof option.id === "string" && option.id.trim().length > 0);
}

export function findProviderConfigOption(configOptions) {
  if (!Array.isArray(configOptions)) return undefined;
  return (
    configOptions.find((option) => option?.category === "provider" && option.type === "select" && typeof option.id === "string" && option.id.trim().length > 0) ??
    configOptions.find((option) => option?.id === "provider" && option.type === "select")
  );
}

/**
 * ACP v2 names a config option's id `configId`; the compat shape T3 reads (and this host keeps)
 * calls it `id`. Unknown option kinds are dropped rather than failing the whole setup.
 */
export function normalizeConfigOptions(options) {
  if (!Array.isArray(options)) return undefined;
  return options.flatMap((option) => {
    if (!isRecord(option)) return [];
    if (option.type !== "select" && option.type !== "boolean") return [];
    const id = typeof option.id === "string" ? option.id : typeof option.configId === "string" ? option.configId : undefined;
    return id === undefined ? [] : [{ ...option, id }];
  });
}

/** Mistral Vibe 3.1 sends its reasoning level under `thinking`, which ACP never defined. */
export function findThoughtLevelConfigOption(configOptions, hooks) {
  if (!Array.isArray(configOptions)) return undefined;
  const preferredId = text(hooks?.configIds?.effort);
  if (preferredId !== undefined) {
    const byId = configOptions.find((option) => option?.id === preferredId && option.type === "select");
    if (byId !== undefined) return byId;
  }
  return (
    configOptions.find((option) => option?.category === "thought_level" && option.type === "select") ??
    configOptions.find((option) => option?.category === "reasoning" && option.type === "select") ??
    configOptions.find((option) => option?.category === "reasoning_effort" && option.type === "select") ??
    configOptions.find((option) => option?.category === "thinking" && option.type === "select") ??
    configOptions.find((option) => option?.id === "reasoning_effort" && option.type === "select")
  );
}

export function collectConfigOptionValues(option) {
  return option?.type === "select" ? flattenSelectChoices(option.options).map((choice) => choice.value) : [];
}

const KIRO_EFFORT_LABELS = Object.freeze({
  none: "None",
  low: "Low",
  medium: "Medium",
  high: "High",
  xhigh: "Extra High",
  max: "Max",
});

/**
 * The model catalog in Muse's `{models}` shape: ids, names, a default, efforts and a default effort.
 *
 * `agentId` carries the per-agent catalog rules from acpAgents.mjs: Mistral Vibe's `thinking`
 * option describes only the session's current model, and Kiro sends each model's levels under
 * `_meta.kiro` (effortLevels/defaultEffortLevel). The generic entry keeps the session levels on
 * every model, as before.
 */
export function acpModelCatalog(setup = {}, agentId = "default") {
  const hooks = acpAgentHooks(agentId);
  const configOptions = Array.isArray(setup.configOptions) ? setup.configOptions : [];
  const modelState = isRecord(setup.models) ? setup.models : null;
  const modelOption = findModelConfigOption(configOptions, hooks);
  const currentModelId = modelOption !== undefined ? text(modelOption.currentValue) : text(modelState?.currentModelId);
  const candidates = modelOption !== undefined
    ? flattenSelectChoices(modelOption.options).map((choice) => ({ id: choice.value, name: choice.name, description: choice.description, meta: choice._meta }))
    : (Array.isArray(modelState?.availableModels) ? modelState.availableModels : []).map((model) => ({ id: model?.modelId, name: model?.name, description: model?.description, meta: model?._meta }));
  const effortOption = findThoughtLevelConfigOption(configOptions, hooks);
  const sessionEfforts = effortOption === undefined ? [] : flattenSelectChoices(effortOption.options).map((choice) => ({ id: choice.value, label: text(choice.name) ?? choice.value, ...(text(choice.description) ? { description: text(choice.description) } : {}) }));
  const sessionEffort = text(effortOption?.currentValue);
  const seen = new Set();
  const models = [];
  for (const candidate of candidates) {
    const id = text(candidate.id);
    if (id === undefined || seen.has(id)) continue;
    seen.add(id);
    const meta = candidate.meta ?? (Array.isArray(modelState?.availableModels) ? modelState.availableModels.find((model) => model?.modelId === id)?._meta : undefined);
    const kiro = isRecord(meta) && isRecord(meta.kiro) ? meta.kiro : undefined;
    let efforts;
    let defaultEffort;
    if (kiro !== undefined && (kiro.hasEffort === false || Array.isArray(kiro.effortLevels))) {
      efforts = kiro.hasEffort === false || !Array.isArray(kiro.effortLevels)
        ? []
        : kiro.effortLevels
            .filter((level) => typeof level === "string" && level.length > 0)
            .map((level) => ({ id: level, label: KIRO_EFFORT_LABELS[level] ?? level }));
      defaultEffort = text(kiro.defaultEffortLevel);
    } else if (effortOption === undefined) {
      efforts = [];
    } else if (isRecord(meta) && meta.supportsReasoningEffort === false) {
      efforts = [];
    } else if (isRecord(meta) && Array.isArray(meta.reasoningEfforts)) {
      efforts = meta.reasoningEfforts
        .filter((level) => isRecord(level) && typeof level.value === "string" && level.value.length > 0)
        .map((level) => ({ id: level.value, label: text(level.label) ?? level.value }));
      defaultEffort = text(meta.reasoningEffort);
    } else if (hooks.modelEfforts === "current-model" && id !== currentModelId) {
      // Mistral Vibe 3.1 sends its `thinking` levels for the session's model only.
      efforts = [];
    } else {
      efforts = sessionEfforts;
      defaultEffort = sessionEffort;
    }
    if (efforts.length > 0 && !efforts.some((effort) => effort.id === defaultEffort)) defaultEffort = undefined;
    models.push({
      id,
      name: text(candidate.name) ?? id,
      isDefault: id === currentModelId,
      efforts: efforts.map((effort) => ({ ...effort, ...(effort.id === defaultEffort ? { isDefault: true } : {}) })),
      ...(defaultEffort === undefined ? {} : { defaultEffort }),
    });
  }
  const permissionModes = typeof hooks.advertisedModes === "function" ? hooks.advertisedModes(setup) : undefined;
  return { models, ...(permissionModes === undefined ? {} : { permissionModes }) };
}
