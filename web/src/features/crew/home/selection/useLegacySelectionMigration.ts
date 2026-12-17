import { useEffect, useRef } from "react";
import type { BotSelectionView } from "../../../../generated/BotSelectionView";
import type { EngineModels } from "../../../../api/types";
import { toWireProvider } from "../crewProfileCodec";
import type { CrewRoleConfig } from "../crewProfileTypes";
import { putBotSelection, putGlobalBotSelection } from "../crewChannelApi";
import { migrateLegacyRoleSelection } from "./crewSelectionMigration";

/**
 * Persists one safe version 2 migration for each loaded legacy-only bot: an authoritative live
 * catalog, the same provider and an exact model (for a non-default effort) or the default
 * sentinel, and a unique offered effort (or Default). The view must still be legacy-only
 * (`record === null`, not resolved from a record, not ambiguous), so an unmatched label stays
 * explicit and is never auto-written. The write is attempted once per role + live catalog; a
 * failed write leaves the legacy view usable, and the next valid catalog or role edit retries.
 */
export function useLegacySelectionMigration(
  scope: string,
  roles: readonly CrewRoleConfig[],
  byEngine: Record<string, EngineModels>,
  views: Readonly<Record<string, BotSelectionView>>,
  updateView: (expectedScope: string, id: string, view: BotSelectionView) => void,
  isCurrentScope: (expectedScope: string) => boolean,
  enabled = true,
): void {
  const attempted = useRef(new Set<string>());
  const updateRef = useRef(updateView);
  updateRef.current = updateView;

  useEffect(() => {
    if (!enabled) return;
    for (const role of roles) {
      const view = views[role.id];
      if (!view || view.record !== null || view.resolved.from_record || view.resolved.ambiguous) continue;
      const catalog = byEngine[toWireProvider(role.provider)];
      if (!catalog) continue;
      // The server resolves a legacy bot on its own provider; a view naming another provider
      // (or a catalog that answers for another engine) is not a safe migration source.
      if (toWireProvider(view.resolved.provider) !== catalog.engine) continue;
      const record = migrateLegacyRoleSelection(role, catalog);
      if (!record) continue;
      const key = [scope, role.id, role.provider, role.model, role.effort, catalog.engine, catalog.checked_at].join("\u0000");
      if (attempted.current.has(key)) continue;
      attempted.current.add(key);
      const write = scope === "global"
        ? putGlobalBotSelection(role.id, record)
        : putBotSelection(scope, role.id, record);
      void write
        .then((saved) => {
          if (isCurrentScope(scope)) updateRef.current(scope, role.id, saved);
        })
        .catch(() => {
          // Leave the legacy view in place; normal selection validation still guards every save.
        });
    }
  }, [scope, roles, byEngine, views, isCurrentScope, enabled]);
}