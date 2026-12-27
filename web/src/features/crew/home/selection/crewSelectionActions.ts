import type { BotSelectionView } from "../../../../generated/BotSelectionView";
import type { EngineModels, ModelInfo } from "../../../../api/types";
import { fromWireProjectProfile, toWireProvider } from "../crewProfileCodec";
import { enqueueProjectWrite, useCrewProfiles } from "../crewProfileStore";
import type { CrewRoleConfig, ProjectCrewProfile } from "../crewProfileTypes";
import {
  deleteBotSelection,
  deleteProjectCrewProfile,
  getBotSelection,
  getGlobalBotSelection,
  getProjectCrewProfile,
  putBotSelection,
  putGlobalBotSelection,
  putProjectCrewProfile,
  type WireProjectCrewProfile,
} from "../crewChannelApi";
import {
  buildSelectionRecord,
  effectiveEffortId,
  selectionNeedsChoice,
  selectionPreflightError,
} from "./crewSelection";
import { migrateLegacyRoleSelection } from "./crewSelectionMigration";

/** The selection edit state both the setup save and its preflight read. */
export interface CrewSelectionSaveState {
  views: Readonly<Record<string, BotSelectionView>>;
  efforts: Readonly<Record<string, string | null>>;
  touched: Readonly<Record<string, boolean>>;
}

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
 * The person-readable reason Save must wait before any profile save: an unmatched legacy effort,
 * a disappeared model, or a deterministic v2 refusal on a touched role. Only enabled bots are
 * validated, because only those can run. Null means the save may proceed.
 */
export function selectionSaveBlock(
  enabledRoles: readonly CrewRoleConfig[],
  state: CrewSelectionSaveState,
  byEngine: Record<string, EngineModels>,
  liveModelsFor: (provider: string) => readonly ModelInfo[] | undefined,
): string | null {
  const needsChoice = enabledRoles.filter((role) =>
    selectionNeedsChoice(
      state.views[role.id],
      role.id in state.efforts,
      liveModelsFor(role.provider),
    ),
  );
  const preflight = enabledRoles
    .filter((role) => state.touched[role.id] || role.id in state.efforts)
    .map((role) => selectionPreflightError(role, state.views[role.id], state.efforts, byEngine))
    .filter((message): message is string => message !== null);
  if (needsChoice.length === 0 && preflight.length === 0) return null;
  const parts: string[] = [];
  if (needsChoice.length > 0) {
    parts.push(
      `Choose effort/model for ${needsChoice.map((role) => role.name || role.id).join(", ")} before saving.`,
    );
  }
  for (const refusal of preflight) {
    if (!parts.includes(refusal)) parts.push(refusal);
  }
  return parts.join(" ");
}

/** Read the stored profile before a setup save so an unexpected selection refusal can restore it. */
export function fetchProjectProfileForRollback(
  projectId: string,
): Promise<WireProjectCrewProfile | null> {
  return getProjectCrewProfile(projectId).catch(() => null);
}

/**
 * After a setup profile save, undo the selection writes that did apply and restore the previous
 * profile when its state can be written back. A later save must never be undone by this one.
 */
export async function rollbackSetupSelections(
  projectId: string,
  applied: readonly string[],
  views: Readonly<Record<string, BotSelectionView>>,
  previousProfile: WireProjectCrewProfile | null,
  savedProfile: ProjectCrewProfile,
): Promise<{ profileState: string; errors: string[] }> {
  const errors: string[] = [];
  let profileState = "The Team setup profile changed before it could be restored.";
  const ownsProfile = () => useCrewProfiles.getState().projects[projectId] === savedProfile;
  // Check inside the same queue as saves and resets. A later edit may also replace the
  // optimistic cache while a selection write or the profile response is in flight.
  await enqueueProjectWrite(projectId, async () => {
    for (const roleId of [...applied].reverse()) {
      if (!ownsProfile()) return;
      const prior = views[roleId]?.record ?? null;
      try {
        if (prior) await putBotSelection(projectId, roleId, prior);
        else await deleteBotSelection(projectId, roleId);
      } catch (error) {
        errors.push(`${roleId}: ${error instanceof Error ? error.message : "restore failed"}`);
      }
    }
    if (!ownsProfile()) return;
    if (!previousProfile) {
      profileState = "The Team setup profile may have been saved, but the selection change was not applied.";
      return;
    }
    if (previousProfile.state !== "ready" && previousProfile.state !== "stale" && previousProfile.state !== "unconfigured") {
      profileState = "The Team setup profile was saved, but the selection change was not applied.";
      return;
    }
    try {
      const restored = previousProfile.state === "unconfigured"
        ? await deleteProjectCrewProfile(projectId)
        : await putProjectCrewProfile(projectId, previousProfile);
      profileState = "The previous Team setup profile was restored.";
      if (!ownsProfile()) return;
      const state = useCrewProfiles.getState();
      const profile = fromWireProjectProfile(restored, state.global, savedProfile);
      useCrewProfiles.setState({ projects: { ...state.projects, [projectId]: profile } });
    } catch (error) {
      profileState = "The saved Team setup profile remains in place.";
      errors.push(`profile: ${error instanceof Error ? error.message : "restore failed"}`);
    }
  });
  return { profileState, errors };
}

/**
 * Save each touched role's v2 record after its profile save, in roster order, reporting each
 * applied role so a later failure can roll back what already succeeded.
 *
 * An untouched role on a fresh proposal has no selection view (the bot did not exist when the
 * screen loaded). When its legacy fields safely migrate, persist that v2 record now instead of
 * leaving it legacy-only until the profile is reopened. Existing legacy views are left to the
 * load migration so this never rewrites a view the person is looking at.
 */
export async function saveTouchedSelections(
  scope: string,
  roles: readonly CrewRoleConfig[],
  state: CrewSelectionSaveState,
  byEngine: Record<string, EngineModels>,
  onSaved?: (roleId: string) => void,
): Promise<void> {
  for (const role of roles) {
    const view = state.views[role.id];
    if (state.touched[role.id] || role.id in state.efforts) {
      const effortId = effectiveEffortId(role, view, state.efforts);
      await saveBotSelection(scope, role.id, role, view, effortId);
      onSaved?.(role.id);
      continue;
    }
    if (view !== undefined) continue;
    const record = migrateLegacyRoleSelection(role, byEngine[toWireProvider(role.provider)]);
    if (!record) continue;
    if (scope === "global") await putGlobalBotSelection(role.id, record);
    else await putBotSelection(scope, role.id, record);
    onSaved?.(role.id);
  }
}
