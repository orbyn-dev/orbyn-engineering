import { quickLauncherShortcutLabel } from "../../../../product/shell/shortcutLabels";
import { navigate } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui";
import { useQuickLauncher } from "../../../launcher";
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

/** Platform-appropriate shortcut badge shown beside "Point and Chat". */
export function pointAndChatShortcut(): string {
  return quickLauncherShortcutLabel(useUi.getState().quickLauncherShortcut);
}

/**
 * Triggers the Point and Chat quick-launcher / snap overlay action when running in the desktop
 * shell, falling back to Snap Shot capture or the in-app Quick Jump palette in pure web mode.
 */
export function triggerPointAndChat(): void {
  const launcherClient = useQuickLauncher.getState().client;
  if (launcherClient) {
    void launcherClient.openLauncher();
    return;
  }
  const snapshot = useSnapshot.getState();
  if (snapshot.status === "ready" && snapshot.state?.enabled) {
    void snapshot.captureFromPerson();
    return;
  }
  useUi.getState().setPalette("root");
}

/** Opens the Skills & workflows library route. */
export function openSkillsWorkflows(): void {
  navigate({ name: "skills" });
}
