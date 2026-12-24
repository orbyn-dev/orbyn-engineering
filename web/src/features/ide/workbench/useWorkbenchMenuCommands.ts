import { useCommand } from "../../../product/shell/shortcuts";
import { useIdeMode } from "../ideModeStore";
import { revealInFinder } from "./tabUtils";
import type { WorkbenchShortcutDeps } from "./useWorkbenchShortcuts";

function canRunWorkbenchCommand(): boolean {
  return !document.querySelector('dialog[open], [aria-modal="true"], .main-view[hidden] .code-workspace');
}

/** Wires native File / Edit / View / Go menu commands to live Code workbench actions. */
export function useWorkbenchMenuCommands(deps: WorkbenchShortcutDeps, diffPath: string | null): void {
  const ready = canRunWorkbenchCommand;

  useCommand("ide.save", () => {
    deps.save();
    return true;
  }, ready);

  useCommand("ide.saveAll", () => {
    deps.saveAll();
    return true;
  }, ready);

  useCommand("ide.closeTab", () => {
    if (deps.diffActive) deps.session.store.setState({ diff: null });
    else if (deps.current) deps.close(deps.current);
    return true;
  }, ready);

  useCommand("ide.reveal", () => {
    const targetPath = diffPath ?? deps.current?.file.path;
    if (targetPath) void revealInFinder(deps.session, targetPath);
    return true;
  }, ready);

  useCommand("ide.find", () => {
    useIdeMode.getState().setNarrowThreadActive(false);
    const target = deps.currentEditable ? deps.activeEditor() : null;
    if (target) target.run("find");
    else deps.focusSidebar("Search");
    return true;
  }, ready);

  useCommand("ide.replace", () => {
    useIdeMode.getState().setNarrowThreadActive(false);
    const target = deps.currentEditable ? deps.activeEditor() : null;
    if (target) target.run("replace");
    else deps.focusSidebar("Search");
    return true;
  }, ready);

  useCommand("ide.toggleExplorer", () => {
    useIdeMode.getState().setNarrowThreadActive(false);
    if (deps.toolVisible) deps.session.store.setState({ tool: null });
    else deps.pickTool("Explorer");
    return true;
  }, ready);

  useCommand("ide.toggleTerminal", () => {
    if (deps.browserReadOnly) return true;
    useIdeMode.getState().setNarrowThreadActive(false);
    deps.toggleTerminal();
    return true;
  }, ready);

  useCommand("ide.splitEditor", () => {
    if (!deps.narrow && deps.canSplit) deps.toggleSplit();
    return true;
  }, ready);

  useCommand("ide.goToFile", () => {
    useIdeMode.getState().setNarrowThreadActive(false);
    deps.openPicker("file");
    return true;
  }, ready);

  useCommand("ide.goToLine", () => {
    useIdeMode.getState().setNarrowThreadActive(false);
    if (deps.currentEditable) deps.activeEditor()?.run("line");
    return true;
  }, ready);
}
