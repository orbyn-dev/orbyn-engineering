import { X } from "lucide-react";
import { useRef, type KeyboardEvent, type ReactNode } from "react";
import { panelOverlays, useLayoutWidth } from "../../lib/useLayout";
import { fileName, isFileTab, parseFileTab, useUi, type FileTabId } from "../../product/state/ui";
import { Button, IconButton } from "../../ui/controls";
import { useEscapeClose } from "../../ui/useEscapeClose";
import { useFileTabNames } from "../workspace";
import { EditorTitleExtras } from "./editor/EditorTitleExtras";
import { FileTab } from "./files/FileTab";
import { PanelResizer } from "./PanelHost";
import { PANEL_DEFAULT } from "./strip/panelWidth";
import { PanelTabBar } from "./strip/PanelTabBar";
import { tabOf } from "./strip/tabs";

/** The title line of the open file: its name and the worktree it is in. */
function Title({ tab }: { tab: FileTabId }) {
  const target = parseFileTab(tab);
  const placed = target && (target.kind === "explorer" || target.kind === "worktree") ? target : null;
  const names = useFileTabNames(placed ? placed.projectId : "", placed ? placed.worktreeId : "", null);
  const subtitle = !names.worktree ? null : names.project ? `${names.project} · ${names.worktree}` : names.worktree;
  return (
    <div className="ctx-title">
      <b>{target?.kind === "explorer" ? fileName(target.path) : tabOf(tab).label}</b>
      {subtitle ? <span className="ctx-sub">{subtitle}</span> : null}
      <EditorTitleExtras threadId={null} tabId={tab} onSave={() => undefined} />
    </div>
  );
}

/**
 * A page of no thread (home, a new thread, a project) with the side panel beside it, when files are open. With no
 * thread there is nothing for the panel to show but those files, read-only: no Changes, Browser or Activity tab, and
 * no composer. Without an open file the page fills the window as it always did.
 */
const fileDomId = (id: string) => `f${[...id].reduce((hash, char) => (hash * 31 + char.charCodeAt(0)) >>> 0, 7).toString(36)}`;

export function FilePanelAside() {
  const ideIntegrated = useUi((state) => state.ideIntegrated);
  const open = useUi((state) => state.panelOpen);
  const order = useUi((state) => state.panelTabOrder);
  const chosen = useUi((state) => state.panelTab);
  const width = useUi((state) => state.panelWidth);
  const closePanel = useUi((state) => state.closePanel);
  const closeTab = useUi((state) => state.closePanelTab);
  const openFileTab = useUi((state) => state.openFileTab);
  const layout = useLayoutWidth();
  const list = useRef<HTMLDivElement>(null);
  const files = order.filter(isFileTab);
  // The chosen surface may be one of a thread's the panel cannot show here; the first file stands in.
  const tab = files.find((id) => id === chosen) ?? files[0] ?? null;
  const shown = !ideIntegrated && open && tab !== null;
  const sheet = !ideIntegrated && layout === "phone";
  const mode = sheet ? "sheet" : panelOverlays(layout) ? "overlay" : "docked";
  const reading = useUi((state) => state.workspaceLayout === "reading");
  const readingDrawer = reading && mode === "docked";
  useEscapeClose(shown && mode === "overlay", closePanel, () =>
    document.querySelector<HTMLElement>("[data-panel-toggle]"),
  );
  if (!shown) return null;

  const focusTab = (id: FileTabId) => requestAnimationFrame(() => list.current?.querySelector<HTMLElement>(`[data-tab="${CSS.escape(id)}"] [role="tab"]`)?.focus());
  const selectFile = (id: FileTabId) => {
    const target = parseFileTab(id);
    if (tab !== id && target) openFileTab(target);
  };
  const onTabKey = (event: KeyboardEvent<HTMLDivElement>) => {
    const current = (event.target as HTMLElement).closest<HTMLElement>("[data-tab]")?.dataset.tab as FileTabId | undefined;
    if (!current) return;
    if (event.key === "Delete" || event.key === "Backspace") {
      event.preventDefault();
      closeTab(current);
      return;
    }
    const at = files.indexOf(tab);
    const next =
      event.key === "ArrowRight" ? (at + 1) % files.length
      : event.key === "ArrowLeft" ? (at - 1 + files.length) % files.length
      : event.key === "Home" ? 0
      : event.key === "End" ? files.length - 1
      : -1;
    const target = files[next];
    if (!target) return;
    event.preventDefault();
    selectFile(target);
    focusTab(target);
  };

  return (
    <>
      {mode === "overlay" ? (
        <button
          type="button"
          className="context-scrim"
          tabIndex={-1}
          aria-label="Dismiss side panel"
          onClick={closePanel}
        />
      ) : null}
      <aside className="context" aria-label="Files" data-mode={mode} style={!sheet && !readingDrawer ? { width: width ?? PANEL_DEFAULT } : undefined}>
        {sheet || readingDrawer ? null : <PanelResizer />}
        {sheet ? (
          <header className="drawer-head">
            <Button small onClick={closePanel}>
              Back to thread
            </Button>
            <span className="end">
              <IconButton label="Close side panel" onClick={closePanel}>
                <X size={16} aria-hidden />
              </IconButton>
            </span>
          </header>
        ) : null}
        <PanelTabBar
          listRef={list}
          shown={files}
          active={tab}
          tabMeta={(id) => tabOf(id)}
          domId={fileDomId}
          panelPrefix="context-"
          onSelectTab={(id) => selectFile(id as FileTabId)}
          onCloseTab={(id) => closeTab(id)}
          onTabKey={onTabKey}
          endControls={
            sheet ? undefined : (
              <IconButton label="Close side panel" onClick={closePanel}>
                <X size={14} aria-hidden />
              </IconButton>
            )
          }
        />
        <Title tab={tab} />
        <div className="context-body">
          <div id={`context-${fileDomId(tab)}`} role="tabpanel" aria-labelledby={`context-tab-${fileDomId(tab)}`} className="tabpanel" data-flush>
            <FileTab key={tab} id={tab} threadId={null} />
          </div>
        </div>
      </aside>
    </>
  );
}

export function WithFilePanel({ children }: { children: ReactNode }) {
  const ideIntegrated = useUi((state) => state.ideIntegrated);
  const open = useUi((state) => state.panelOpen);
  const hasFileTab = useUi((state) => state.panelTabOrder.some(isFileTab));
  const layout = useLayoutWidth();
  const shown = !ideIntegrated && open && hasFileTab;
  if (!shown) return <>{children}</>;
  const sheet = !ideIntegrated && layout === "phone";
  return (
    <div className="thread-layout">
      <div className="thread-main" hidden={sheet}>
        {children}
      </div>
      <FilePanelAside />
    </div>
  );
}
