import { bridge } from "../../../api/bridge";
import { saveTextFile } from "./download";

/** How a save ended. `cancelled` is a person closing the system dialog: nothing was written and nothing is said. */
export type SaveOutcome = "saved" | "cancelled" | "failed";

/** The desktop shell's own save command (`save_run_page`, docs/crew-run-page.md): the system file dialog, which remembers the
 * last folder and pre-fills only the plain file name. It answers the chosen path, or null on cancel. The page never keeps
 * the path: a path carries the person's name and folders, and the PR comment must not (frame `runpage-publish-menu`). */
const SAVE_COMMAND = "save_run_page";

/** True when this window is the desktop shell, so Save as file opens the system dialog; in a browser it is a download. */
export const hasDesktopSave = (): boolean => typeof bridge()?.invoke === "function";

/** Writes the page: through the desktop shell when there is one, otherwise as a browser download. Never throws. */
export async function savePage(name: string, contents: string): Promise<SaveOutcome> {
  const invoke = bridge()?.invoke;
  if (!invoke) {
    try {
      saveTextFile(name, contents);
      return "saved";
    } catch {
      return "failed";
    }
  }
  try {
    const path = await invoke(SAVE_COMMAND, { name, contents });
    return typeof path === "string" ? "saved" : "cancelled";
  } catch {
    return "failed";
  }
}
