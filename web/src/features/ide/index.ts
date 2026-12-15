import { lazy } from "react";

export { IdeModeSwitch } from "./IdeModeSwitch";
// Session state survives unmounts. The editor, terminal and workbench load on first use.
export const IdeWorkspace = lazy(() => import("./IdeWorkspace").then(module => ({ default: module.IdeWorkspace })));
export { effectiveDock, effectiveMode, useIdeMode } from "./ideModeStore";
export { pendingCodeChanges, prepareCodeExit } from "./session/codeSession";
