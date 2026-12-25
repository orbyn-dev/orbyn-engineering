// eslint-disable-next-line architecture/boundaries -- direct store subpath avoids pulling the full ide barrel into initial boot
import { useIdeMode } from "../../../features/ide/ideModeStore";
import type { Route } from "../../../product/state/route";

export function inCode() {
  const { status, localMode } = useIdeMode.getState();
  return status?.available ? status.mode === "ide" : localMode === "ide";
}

const codeMenuCommands = new Set([
  "ide.openFolder",
  "ide.save",
  "ide.saveAll",
  "ide.closeTab",
  "ide.reveal",
  "ide.find",
  "ide.replace",
  "ide.toggleExplorer",
  "ide.toggleTerminal",
  "ide.toggleChat",
  "ide.splitEditor",
  "ide.goToFile",
  "ide.goToLine",
]);

// Code owns its own accelerators. The shell may still change the mode, theme
// or preferences, but a saved Chat binding must never act on the parked route.
const codeCommands = new Set([
  "ide.toggleMode", "appearance.cycle", "settings.open", "updates.check", "keybindings.reload", "privacy.toggle",
  ...codeMenuCommands,
]);

export function acceptsCommand(command: string) {
  if (inCode() && useIdeMode.getState().status?.available) {
    return command === "ide.toggleMode" || command === "privacy.toggle" || command === "settings.open";
  }
  if (!inCode() && codeMenuCommands.has(command)) return false;
  return !inCode() || codeCommands.has(command);
}

export function chatAddress(route: Route) {
  return route.name === "archive" || route.name === "thread" || route.name === "new" || route.name === "home" || route.name === "project";
}
