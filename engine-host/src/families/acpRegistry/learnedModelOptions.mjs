// Binding-keyed JSON persistence and discovery helpers for ACP registry learned model options.

import { createHash, randomBytes } from "node:crypto";
import fs from "node:fs/promises";
import path from "node:path";

const isRecord = (value) => typeof value === "object" && value !== null && !Array.isArray(value);

function sha256Hex(value) {
  return createHash("sha256").update(JSON.stringify(value)).digest("hex");
}

function deepEqual(left, right) {
  return JSON.stringify(left) === JSON.stringify(right);
}

async function writeFileAtomically(filePath, contents) {
  const dir = path.dirname(filePath);
  await fs.mkdir(dir, { recursive: true });
  const tempPath = path.join(dir, `.${path.basename(filePath)}.${process.pid}.${randomBytes(6).toString("hex")}.tmp`);
  try {
    await fs.writeFile(tempPath, contents, "utf8");
    await fs.rename(tempPath, filePath);
  } catch (cause) {
    await fs.unlink(tempPath).catch(() => {});
    throw cause;
  }
}

function decodeStoredOptions(raw) {
  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return undefined;
  }
  if (
    !isRecord(parsed) ||
    typeof parsed.binding !== "string" ||
    !(parsed.version === null || typeof parsed.version === "string") ||
    !isRecord(parsed.models)
  ) {
    return undefined;
  }
  const models = new Map();
  for (const [modelId, options] of Object.entries(parsed.models)) {
    if (Array.isArray(options)) models.set(modelId, options);
  }
  return { binding: parsed.binding, version: parsed.version, models };
}

/**
 * Per-model options kept on disk, trusted only for the agent binding and version they were read from.
 * Live sessions replace an entry; discovery only fills models nothing has reported yet.
 */
export async function makeAcpRegistryLearnedModelOptionsStore({ cacheDir, instanceId, settings = {} }) {
  const filePath = path.join(cacheDir, `acp-model-options-${sha256Hex(instanceId)}.json`);
  const binding = sha256Hex({
    source: settings.source ?? null,
    agentId: settings.agentId ?? null,
    commandPath: settings.commandPath ?? null,
    commandArgs: settings.commandArgs ?? null,
    distribution: settings.distribution ?? null,
  });

  let saved;
  try {
    const raw = await fs.readFile(filePath, "utf8");
    const decoded = decodeStoredOptions(raw);
    if (decoded?.binding === binding) {
      saved = { version: decoded.version, models: decoded.models };
    }
  } catch {
    saved = undefined;
  }

  let state = {
    version: null,
    models: new Map(),
    saved,
  };

  let lockTail = Promise.resolve();
  const withLock = async (fn) => {
    const prev = lockTail;
    let release;
    lockTail = new Promise((resolve) => {
      release = resolve;
    });
    await prev;
    try {
      return await fn();
    } finally {
      release();
    }
  };

  const persist = async (current) => {
    try {
      await writeFileAtomically(
        filePath,
        JSON.stringify({
          binding,
          version: current.version,
          models: Object.fromEntries(current.models),
        }),
      );
    } catch {
      // Persistence failure is non-fatal; in-memory learned options stay intact.
    }
  };

  const update = (next) =>
    withLock(async () => {
      const updated = next(state);
      if (updated === state) return;
      state = updated;
      await persist(updated);
    });

  return {
    filePath,
    binding,
    async get() {
      return new Map(state.models);
    },
    async setVersion(version) {
      await update((current) => {
        if (version === null || version === undefined || version === current.version) return current;
        const learnedThisRun = current.version === null ? current.models : new Map();
        const stored = current.saved?.version === version ? current.saved.models : new Map();
        return { version, models: new Map([...stored, ...learnedThisRun]), saved: undefined };
      });
    },
    async learn(modelId, options, source) {
      if (typeof modelId !== "string" || !Array.isArray(options)) return;
      await update((current) => {
        const existing = current.models.get(modelId);
        if (existing !== undefined && (source === "discovered" || deepEqual(existing, options))) {
          return current;
        }
        const nextModels = new Map(current.models);
        nextModels.set(modelId, options);
        return { ...current, models: nextModels };
      });
    },
    async clear() {
      await update((current) => ({ ...current, models: new Map(), saved: undefined }));
    },
  };
}

/** The model-specific options a session reported for its current model. */
export function acpRegistryCurrentModelOptions(configuration) {
  if (
    !isRecord(configuration) ||
    configuration.currentModelId === null ||
    configuration.currentModelId === undefined ||
    (Array.isArray(configuration.configOptions) &&
      configuration.configOptions.length === 0 &&
      configuration.modelsFromModelSelect !== true)
  ) {
    return undefined;
  }
  const modelOptionIds = new Set(Array.isArray(configuration.modelOptionIds) ? configuration.modelOptionIds : []);
  const configOptions = Array.isArray(configuration.configOptions) ? configuration.configOptions : [];
  return {
    modelId: configuration.currentModelId,
    options: configOptions.filter((option) => isRecord(option) && modelOptionIds.has(option.id)),
  };
}

/** Adds learned options to models that are not the session's own and lack them. */
export function withAcpRegistryLearnedModelOptions(provider, learned) {
  if (!isRecord(provider) || !Array.isArray(provider.models) || !(learned instanceof Map) || learned.size === 0) {
    return provider;
  }
  let changed = false;
  const models = provider.models.map((model) => {
    const options = learned.get(model.slug);
    if (model.isCustom || model.isDefault === true || options === undefined) return model;
    const current = Array.isArray(model.capabilities?.optionDescriptors) ? model.capabilities.optionDescriptors : [];
    const missing = options.filter((option) => !current.some(({ id }) => id === option.id));
    if (missing.length === 0) return model;
    changed = true;
    return {
      ...model,
      capabilities: {
        ...(isRecord(model.capabilities) ? model.capabilities : {}),
        optionDescriptors: [...current, ...missing],
      },
    };
  });
  return changed ? { ...provider, models } : provider;
}

/**
 * Visible models whose options no session has reported yet: favorites first, then the
 * user's model order, then the agent's. Models that advertise their reasoning levels are skipped.
 */
export function acpRegistryModelsToDiscover({ provider, settings = {}, learned = new Map() }) {
  if (!isRecord(provider) || !Array.isArray(provider.models)) return [];
  const preferences = settings.providerModelPreferences?.[provider.instanceId];
  const hidden = new Set(Array.isArray(preferences?.hiddenModels) ? preferences.hiddenModels : []);
  const rank = (slugs) => new Map(slugs.map((slug, index) => [slug, index]));
  const favoriteRank = rank(
    (Array.isArray(settings.favorites) ? settings.favorites : [])
      .filter((favorite) => favorite?.provider === provider.instanceId)
      .map((favorite) => favorite.model),
  );
  const orderRank = rank(Array.isArray(preferences?.modelOrder) ? preferences.modelOrder : []);
  const catalogRank = rank(provider.models.map((model) => model.slug));
  const ranked = (ranks, slug) => ranks.get(slug) ?? Number.POSITIVE_INFINITY;

  return provider.models
    .filter(
      (model) =>
        !model.isCustom &&
        model.isDefault !== true &&
        !hidden.has(model.slug) &&
        !learned.has(model.slug) &&
        !(model.capabilities?.optionDescriptors ?? []).some(
          (option) => option.type === "select" && option.role === "reasoning",
        ),
    )
    .map((model) => model.slug)
    .toSorted(
      (a, b) =>
        ranked(favoriteRank, a) - ranked(favoriteRank, b) ||
        ranked(orderRank, a) - ranked(orderRank, b) ||
        ranked(catalogRank, a) - ranked(catalogRank, b),
    );
}
