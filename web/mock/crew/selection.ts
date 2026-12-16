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

/** What the mock's live model lists advertise; an unlisted model accepts every legacy label. */
const MOCK_EFFORTS: Record<string, string[]> = {
  "sonnet-4.6": ["low", "medium", "high", "max", "ultracode"],
  "opus-4.6": ["medium", "high", "max"],
  "gpt-6-astra": ["low", "medium", "high", "max"],
  "gpt-6-mini": ["low", "medium", "high"],
  "deepseek-chat": ["off", "low", "medium", "high"],
  "deepseek-reasoner": ["off", "low", "medium", "high", "max"],
};

const MOCK_DEFAULT_MODEL: Record<string, string> = {
  claude: "sonnet-4.6",
  codex: "gpt-6-astra",
  deepseek: "deepseek-chat",
};

const ALL_EFFORTS = ["default", "low", "medium", "high", "xhigh", "max"];

export function isDefaultModel(model: string | undefined): boolean {
  const trimmed = model?.trim() ?? "";
  return trimmed === "" || trimmed === "default";
}

export function mockOffers(model: string, provider: string): string[] {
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

export function mirroredLegacyFields(bot: CrewBotConfig, record: SelectionRecord): CrewBotConfig {
  return {
    ...bot,
    provider: record.provider,
    model: record.model.trim() || "default",
    effort:
      record.effort?.id
        ? legacyEffortFromId(record.effort.id)
        : record.legacy_original
          ? legacyEffortFromId(
              Object.entries(LEGACY_EFFORT_LABEL).find(([, label]) => label === record.legacy_original)?.[0],
            )
          : "default",
  };
}

/** Why a mock PUT is refused, matching the service's 400/422 answers; null when accepted. */
export function mockSelectionError(selection: SelectionRecord | undefined): { status: number; body: unknown } | null {
  if (!selection || selection.version !== 2 || !selection.provider?.trim()) {
    return {
      status: 400,
      body: { code: "invalid_input", message: "selection.version must be 2 and selection.provider must not be empty." },
    };
  }
  const offers = mockOffers(selection.model, selection.provider);
  const effortId = selection.effort?.id;
  if (effortId && !offers.includes(effortId)) {
    return {
      status: 422,
      body: {
        code: "unsupported_option",
        message: `${selection.model || "The default model"} does not offer effort '${effortId}'. Offered effort values: ${offers.join(", ")}.`,
      },
    };
  }
  return null;
}

export function resolveMockSelection(bot: CrewBotConfig, record: SelectionRecord | undefined): BotSelectionView {
  if (record) {
    return {
      record,
      resolved: {
        provider: record.provider,
        ...(isDefaultModel(record.model) ? {} : { model: record.model }),
        ...(record.effort?.id ? { effort: record.effort.id } : {}),
        options: { ...(record.options ?? {}) },
        ambiguous: false,
        ...(record.legacy_original ? { legacy_original: record.legacy_original } : {}),
        from_record: true,
      },
    };
  }
  const legacyEffort = bot.effort ?? "default";
  const legacy = legacyEffort !== "default";
  const offers = mockOffers(bot.model, bot.provider);
  const matched = legacy && offers.includes(legacyEffort) ? legacyEffort : undefined;
  const ambiguous = legacy && matched === undefined;
  return {
    record: null,
    resolved: {
      provider: bot.provider,
      ...(isDefaultModel(bot.model) ? {} : { model: bot.model }),
      ...(matched ? { effort: matched } : {}),
      options: {},
      ambiguous,
      ...(ambiguous ? { legacy_original: LEGACY_EFFORT_LABEL[legacyEffort] ?? legacyEffort } : {}),
      from_record: false,
    },
  };
}
