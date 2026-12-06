import { useEffect } from "react";
import { useQuickLauncher } from "./runtime";

/**
 * Mounts the Quick Launcher runtime once in the main desktop window so global-shortcut
 * configuration stays synced and actions from the menubar/launcher windows navigate the app.
 */
export function LauncherRuntime() {
  const start = useQuickLauncher((state) => state.start);
  useEffect(() => {
    void start({ configure: true });
  }, [start]);
  return null;
}
