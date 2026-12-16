import type { BotSelectionView } from "../../../../generated/BotSelectionView";
import type { CrewRoleConfig } from "../crewProfileTypes";
import {
  getBotSelection,
  getGlobalBotSelection,
  putBotSelection,
  putGlobalBotSelection,
} from "../crewChannelApi";
import { buildSelectionRecord, effectiveEffortId } from "./crewSelection";

/** Load one bot's selection view for a project id or "global" (the default roster). */
export function loadBotSelection(scope: string, botId: string): Promise<BotSelectionView> {
  return scope === "global" ? getGlobalBotSelection(botId) : getBotSelection(scope, botId);
}

/** Save one bot's v2 record to the project or global default-roster scope. */
export function saveBotSelection(
  scope: string,
  botId: string,
  role: CrewRoleConfig,
  view: BotSelectionView | undefined,
  effortId: string | undefined,
): Promise<BotSelectionView> {
  const record = buildSelectionRecord(role, {
    model: view?.resolved.model ?? role.model,
    effortId,
    options: view?.resolved.options,
  });
  return scope === "global"
    ? putGlobalBotSelection(botId, record)
    : putBotSelection(scope, botId, record);
}

/**
 * Save each touched role's v2 record after its profile save, in roster order. Returns the first
 * failure so the caller can keep the draft and show the refusal.
 */
export async function saveTouchedSelections(
  scope: string,
  roles: readonly CrewRoleConfig[],
  state: {
    views: Readonly<Record<string, BotSelectionView>>;
    efforts: Readonly<Record<string, string | null>>;
    touched: Readonly<Record<string, boolean>>;
  },
): Promise<void> {
  for (const role of roles) {
    if (!state.touched[role.id] && !(role.id in state.efforts)) continue;
    const view = state.views[role.id];
    const effortId = effectiveEffortId(role, view, state.efforts);
    await saveBotSelection(scope, role.id, role, view, effortId);
  }
}
