import type { BotSelectionView } from "../../src/generated/BotSelectionView.ts";
import type { CrewBotConfig } from "../../src/generated/CrewBotConfig.ts";
import type { SelectionRecord } from "../../src/generated/SelectionRecord.ts";

const LEGACY_EFFORT_LABEL: Record<string, string> = {
  default: "Default",
  low: "Low",
  medium: "Medium",
  high: "High",
  xhigh: "Extra high",
  max: "Max",
};

/** What the mock's live model lists advertise; an unlisted explicit model accepts every effort id. */
const MOCK_EFFORTS: Record<string, string[]> = {
  "sonnet-4.6": ["low", "medium", "high", "max", "ultracode"],
  "opus-4.6": ["medium", "high", "max"],
  "gpt-6-astra": ["low", "medium", "high", "xhigh", "max"],
  "gpt-6-mini": ["low", "medium", "high"],
  "deepseek-chat": ["off", "low", "medium", "high"],
  "deepseek-reasoner": ["off", "low", "medium", "high", "max"],
};

const MOCK_DEFAULT_MODEL: Record<string, string> = {
  claude: "sonnet-4.6",
  codex: "gpt-6-astra",
  deepseek: "deepseek-reasoner",
};

const KNOWN_PROVIDERS = ["antigravity", "claude", "codex", "cursor", "deepseek", "fx", "gemini", "kiro", "muse", "opencode", "orbyn-harness", "pi"];
const ALL_EFFORTS = ["low", "medium", "high", "xhigh", "max"];

export function isDefaultModel(model: string | undefined): boolean {
  const trimmed = model?.trim() ?? "";
  return trimmed === "" || trimmed === "default";
}

function wireProvider(provider: string): string {
  switch (provider.trim().toLowerCase()) {
    case "claude sdk":
      return "claude";
    case "deepseek harness":
    case "dsh":
      return "deepseek";
    case "agy":
      return "antigravity";
    case "gemini cli":
      return "gemini";
    case "orbyn harness":
    case "orbyn-harness":
    case "harness":
      return "orbyn-harness";
    default:
      return provider.trim().toLowerCase();
  }
}

export function mockOffers(model: string, provider: string): string[] {
  // A default model resolves to the provider's live default model, matching the v2 service's
  // authoritative default-model check and the legacy migration.
  const id = isDefaultModel(model) ? MOCK_DEFAULT_MODEL[provider] ?? "" : model.trim();
  return MOCK_EFFORTS[id] ?? ALL_EFFORTS;
}

function legacyEffortFromId(id: string | undefined): CrewBotConfig["effort"] {
  switch (id?.trim().toLowerCase()) {
    case "low":
      return "low";
    case "medium":
      return "medium";
    case "high":
      return "high";
    case "xhigh":
    case "extra_high":
    case "extra high":
      return "xhigh";
    case "max":
      return "max";
    default:
      return "default";
  }
}

function legacyLabelOf(effort: string): string {
  return LEGACY_EFFORT_LABEL[effort] ?? effort;
}

/** Backend legacy_effort_for: legacy_original first, then record effort, otherwise Default. */
export function mirroredLegacyFields(bot: CrewBotConfig, record: SelectionRecord): CrewBotConfig {
  const fromOriginal = record.legacy_original
    ? legacyEffortFromId(
        Object.entries(LEGACY_EFFORT_LABEL).find(([, label]) => label === record.legacy_original)?.[0],
      )
    : undefined;
  return {
    ...bot,
    // The selection route cannot switch providers; the bot keeps its provider label.
    provider: bot.provider,
    model: record.model.trim(),
    effort: fromOriginal ?? legacyEffortFromId(record.effort?.id),
  };
}

/** Why a mock PUT is refused, matching the service's 400/422 answers; null when accepted. */
export function mockSelectionError(
  selection: SelectionRecord | undefined,
  bot?: CrewBotConfig,
): { status: number; body: unknown } | null {
  if (!selection || selection.version !== 2 || !selection.provider?.trim()) {
    return {
      status: 400,
      body: { code: "invalid_input", message: "selection.version must be 2 and selection.provider must not be empty." },
    };
  }
  if (selection.legacy_original !== undefined) {
    return {
      status: 400,
      body: { code: "invalid_input", message: "selection.legacy_original is owned by the service; omit it." },
    };
  }
  const provider = wireProvider(selection.provider);
  if (!KNOWN_PROVIDERS.includes(provider)) {
    return {
      status: 422,
      body: {
        code: "unsupported_option",
        message: `'${selection.provider.trim()}' is not a registered provider. Offered providers: ${[...KNOWN_PROVIDERS].sort().join(", ")}.`,
      },
    };
  }
  if (bot && provider !== wireProvider(bot.provider)) {
    return {
      status: 422,
      body: {
        code: "unsupported_option",
        message: `This bot uses '${bot.provider.trim()}'; a selection cannot switch providers. Change the bot's provider in the Crew profile, then choose the model. Offered provider: ${bot.provider.trim()}.`,
      },
    };
  }
  const options = selection.options ?? {};
  if (Object.entries(options).some(([key, value]) => !key.trim() || !value.trim())) {
    return {
      status: 400,
      body: { code: "invalid_input", message: "selection.options must not contain an empty key or value." },
    };
  }
  if ("effort" in options) {
    return {
      status: 400,
      body: { code: "invalid_input", message: "selection.options must not carry effort; use selection.effort." },
    };
  }
  const effortId = selection.effort?.id;
  if (effortId) {
    const offers = mockOffers(selection.model, provider);
    if (!offers.includes(effortId)) {
      return {
        status: 422,
        body: {
          code: "unsupported_option",
          message: `${selection.model} does not offer effort '${effortId}'. Offered effort values: ${offers.join(", ")}.`,
        },
      };
    }
  }
  return null;
}

function recordResolved(record: SelectionRecord): BotSelectionView {
  const effortId = record.effort?.id;
  const offers = mockOffers(record.model, wireProvider(record.provider));
  if (effortId && !offers.includes(effortId)) {
    const label = record.effort?.label ?? legacyLabelOf(effortId);
    return {
      record,
      resolved: {
        provider: record.provider,
        ...(isDefaultModel(record.model) ? {} : { model: record.model }),
        options: { ...(record.options ?? {}) },
        ambiguous: true,
        legacy_original: label,
        from_record: true,
      },
    };
  }
  return {
    record,
    resolved: {
      provider: record.provider,
      ...(isDefaultModel(record.model) ? {} : { model: record.model }),
      ...(effortId ? { effort: effortId } : {}),
      options: { ...(record.options ?? {}) },
      ambiguous: false,
      ...(record.legacy_original ? { legacy_original: record.legacy_original } : {}),
      from_record: true,
    },
  };
}

export function resolveMockSelection(bot: CrewBotConfig, record: SelectionRecord | undefined): BotSelectionView {
  const legacyEffort = bot.effort ?? "default";
  const legacy = legacyEffort !== "default";
  const legacyOffers = mockOffers(bot.model, wireProvider(bot.provider));
  const legacyMatched = legacy && legacyOffers.includes(legacyEffort) ? legacyEffort : undefined;
  const legacyOriginal = legacy && legacyMatched === undefined ? legacyLabelOf(legacyEffort) : undefined;
  if (record) {
    const providerAgrees = wireProvider(record.provider) === wireProvider(bot.provider);
    const modelAgrees = record.model.trim() === bot.model.trim();
    const recordEffort = record.effort?.id;
    const sameLegacy =
      recordEffort === legacyMatched && (record.legacy_original ?? undefined) === legacyOriginal;
    // Opaque effort (Off/Minimal/a named variant) has no six-label spelling: a legacy Default
    // is its placeholder, exactly as the backend resolver treats it.
    const placeholder =
      legacyEffort === "default" &&
      !record.legacy_original &&
      (!recordEffort || !ALL_EFFORTS.includes(recordEffort.toLowerCase()));
    if (providerAgrees && modelAgrees && (sameLegacy || placeholder)) {
      return recordResolved(record);
    }
  }
  const ambiguous = legacy && legacyMatched === undefined;
  return {
    record: record ?? null,
    resolved: {
      provider: bot.provider,
      ...(isDefaultModel(bot.model) ? {} : { model: bot.model }),
      ...(legacyMatched ? { effort: legacyMatched } : {}),
      options: {},
      ambiguous,
      ...(ambiguous && legacyOriginal ? { legacy_original: legacyOriginal } : {}),
      from_record: false,
    },
  };
}