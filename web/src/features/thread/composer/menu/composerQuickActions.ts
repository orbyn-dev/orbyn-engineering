import { navigate } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui";
import { useSnapshot } from "../../../snapshot";

/** Guided conversational prompt pre-filled when selecting "Create a routine" from the composer + menu. */
export const ROUTINE_PROMPT_TEMPLATE =
  "Create a recurring routine for this project:\n- Goal: \n- Schedule (e.g. weekdays at 9:00 AM): \n- Checks to run: ";

/** Appends the routine prompt template without clobbering any existing non-empty draft. */
export function appendRoutinePrompt(currentDraft: string): string {
  return currentDraft.trim()
    ? `${currentDraft.trimEnd()}\n\n${ROUTINE_PROMPT_TEMPLATE}`
    : ROUTINE_PROMPT_TEMPLATE;
}

/**
 * Triggers the real interactive Point and Chat capture overlay (`snapshot_capture`) on desktop.
 * Routes to Point and Chat settings when disabled or running in browser-only mode.
 */
export function triggerPointAndChat(): void {
  const snapshot = useSnapshot.getState();
  if (snapshot.status === "ready" && snapshot.state?.supported) {
    if (snapshot.state.enabled && useUi.getState().snapshotEnabled) {
      void snapshot.captureFromPerson();
      return;
    }
    navigate({ name: "plugins", plugin: "snap_shot" });
    return;
  }
  useUi.getState().pushToast(
    "Point and Chat requires the Orbyn desktop app.",
    "done",
    { label: "Open Point and Chat", run: () => navigate({ name: "plugins", plugin: "snap_shot" }) },
  );
}

/** Opens the Skills & workflows library route. */
export function openSkillsWorkflows(): void {
  navigate({ name: "skills" });
}
