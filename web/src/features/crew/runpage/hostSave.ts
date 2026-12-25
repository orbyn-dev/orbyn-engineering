import { bridge } from "../../../api/bridge";
import { saveTextFile } from "../../../lib/download";

/** Why the desktop shell refused or failed a save (`save_run_page`, docs/crew-run-page.md). `reason` is the shell's own
 * one-line text, already stripped of the path, its folder and the file name; it is absent when the rejection had no shape. */
export type SaveFailure = { code: "forbidden" | "unavailable" | "too_large" | "write_failed" | "unknown"; reason?: string };

/** How a save ended. `cancelled` is a person closing the system dialog: nothing was written and nothing is said. `saved`
 * carries the chosen path only from the desktop shell; a browser download has none. */
export type SaveOutcome = { kind: "saved"; path?: string } | { kind: "cancelled" } | { kind: "failed"; failure: SaveFailure | null };

/** How showing a saved file in its folder ended: `missing` is the file having been moved or deleted since the save. */
export type RevealOutcome = "shown" | "missing" | "failed";

/** The desktop shell's own save command: the system file dialog, which remembers the last folder and pre-fills only the
 * plain file name. It answers the chosen path, or null on cancel. The page shows the path in its own state and never
 * keeps it elsewhere: a path carries the person's name and folders, and neither the PR comment nor storage may (frames
 * `runpage-publish-menu`, `runpage-published`). */
const SAVE_COMMAND = "save_run_page";
const REVEAL_COMMAND = "reveal_saved_run_page";
const CODES = ["forbidden", "unavailable", "too_large", "write_failed"] as const;

/** True when this window is the desktop shell, so Save as file opens the system dialog; in a browser it is a download. */
export const hasDesktopSave = (): boolean => typeof bridge()?.invoke === "function";

function failureOf(rejection: unknown): SaveFailure {
  const shape = rejection as { code?: unknown; reason?: unknown } | null;
  const code = CODES.find((one) => one === shape?.code);
  if (!code) return { code: "unknown" };
  return typeof shape?.reason === "string" && shape.reason.trim() ? { code, reason: shape.reason.trim() } : { code };
}

/** Writes the page: through the desktop shell when there is one, otherwise as a browser download. Never throws. */
export async function savePage(name: string, contents: string): Promise<SaveOutcome> {
  const invoke = bridge()?.invoke;
  if (!invoke) {
    try {
      saveTextFile(name, contents);
      return { kind: "saved" };
    } catch {
      return { kind: "failed", failure: null };
    }
  }
  try {
    const path = await invoke(SAVE_COMMAND, { name, contents });
    return typeof path === "string" && path ? { kind: "saved", path } : { kind: "cancelled" };
  } catch (rejection) {
    return { kind: "failed", failure: failureOf(rejection) };
  }
}

/** Shows a file this app run saved in the file manager. The shell accepts only a path `save_run_page` answered. Never throws. */
export async function revealSaved(path: string): Promise<RevealOutcome> {
  const invoke = bridge()?.invoke;
  if (!invoke) return "failed";
  try {
    await invoke(REVEAL_COMMAND, { path });
    return "shown";
  } catch (rejection) {
    return rejection === "missing" ? "missing" : "failed";
  }
}
