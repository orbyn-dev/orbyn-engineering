import { chmodSync, copyFileSync, existsSync, symlinkSync } from "node:fs";
import { join } from "node:path";
import { FAKE_ENGINE } from "../service";

export const suffix = process.platform === "win32" ? ".exe" : "";

/**
 * A PATH entry that runs the protocol double: a link where the OS allows one, and a copy on a stock Windows box, which
 * refuses a file symlink without Developer Mode (EPERM, or EACCES when a policy takes the right away). A copy runs the
 * same, so discovery reads the same on either machine.
 */
export function linkEngine(folder: string, name: string): string {
  const target = join(folder, `${name}${suffix}`);
  if (!existsSync(target)) {
    try {
      symlinkSync(FAKE_ENGINE, target);
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (process.platform !== "win32" || (code !== "EPERM" && code !== "EACCES")) throw error;
      copyFileSync(FAKE_ENGINE, target);
      // chmod follows symlinks. Only adjust the private copy.
      chmodSync(target, 0o755);
    }
  }
  return target;
}
