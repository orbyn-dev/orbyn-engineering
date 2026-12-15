import { registerDevMocks } from "../../src/product/devMocks";

/**
 * Registers every dev/preview mock loader on the shared registry so feature code never imports
 * `web/mock/*` directly. Imported only under `__ORBYN_PREVIEWS__` (and in `test-setup.ts`).
 */
export function registerAllDevMocks(): void {
  registerDevMocks({
    attachments: () => import("../attachments"),
    attention: () => import("../attention"),
    commandBlocks: () => import("../commandBlocks"),
    crewDashboard: () => import("../crewDashboard"),
    cursorThread: () => import("../cursorThread"),
    deviceScreens: () => import("../deviceScreens"),
    devices: () => import("../devices"),
    earlier: () => import("../earlier"),
    engineHost: () => import("../engineHost"),
    issues: () => import("../issues"),
    library: () => import("../library"),
    repos: () => import("../repos"),
    snapshot: () => import("../snapshot"),
  });
}
