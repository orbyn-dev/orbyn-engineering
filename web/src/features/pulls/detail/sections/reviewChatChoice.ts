import type { EngineStatus } from "../../../../api/types";
import { useConnection } from "../../../../product/state/connection";
import { chiefUnavailable, readChief } from "../../../crew";
import { readPreferences } from "../../api";

/** Resolve on click, so a long-open review follows the project's latest Chief. Guide generation is an independent job. */
export async function reviewChatChoice(
  project: string, engines: EngineStatus[] | null | undefined, notify: (text: string) => void,
) {
  const installed = engines?.filter((engine) => engine.installed) ?? [];
  if (!installed.length) {
    notify("Install an engine first.");
    return null;
  }
  if (useConnection.getState().crewPreview) {
    try {
      const chief = await readChief(project);
      if (chief) {
        const provider = installed.find((engine) => engine.id === chief.engine);
        const prefs = await readPreferences(project);
        const disabled = prefs.find(({ key }) => key === "disabled_engines")?.value;
        if (!provider || provider.auth === "logged_out" || !Array.isArray(disabled) || disabled.includes(chief.engine)) {
          notify(chiefUnavailable);
          return null;
        }
        return { engine: chief.engine, model: chief.model, ...(chief.effort ? { effort: chief.effort } : {}) };
      }
    } catch {
      notify(chiefUnavailable);
      return null;
    }
  }
  return { engine: installed[0]!.id, model: null };
}
