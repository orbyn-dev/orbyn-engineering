import { X } from "lucide-react";
import "../../styles/thread-ask.css";
import "../../styles/thread-panels.css";
import "../../styles/documents.css";
import "../../styles/panels/panel-surface.css";
import "../../styles/rich-content.css";
import "../../styles/diff.css";
import "../../styles/toolcalls.css";
import "../../styles/detailsCard.css";
import "../../styles/panelTabs.css";
import "../../styles/panelStrip.css";
import "../../styles/review.css";
import "../../styles/explorer.css";
import "./files/viewer/readOnlyCodeView.css";
import "../../styles/pages.css";
import { useRef, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { panelOverlays, useLayoutWidth } from "../../lib/useLayout";
import { isFileTab, parseFileTab, useUi, type FileTabId } from "../../product/state/ui";
import { IconButton } from "../../ui/controls";
import { captureFocusReturn } from "../../ui/focusReturn";
import { useEscapeClose } from "../../ui/useEscapeClose";
import { useFileTabNames } from "../workspace";
import { FileTab } from "./files/FileTab";
import { PanelResizer } from "./PanelHost";
import { PANEL_DEFAULT } from "./strip/panelWidth";
import { PanelTabBar } from "./strip/PanelTabBar";
import { tabOf } from "./strip/tabs";

/** The tab already names the file. Keep only the owning project and checkout here. */
function Title({ tab }: { tab: FileTabId }) {
  const target = parseFileTab(tab);
  const placed = target && (target.kind === "explorer" || target.kind === "worktree") ? target : null;
  const names = useFileTabNames(placed ? placed.projectId : "", placed ? placed.worktreeId : "", null);
  const subtitle = !names.worktree ? null : names.project ? `${names.project} · ${names.worktree}` : names.worktree;
  return subtitle ? <div className="ctx-title"><span className="ctx-sub">{subtitle}</span></div> : null;
}

/**
 * A page of no thread (home, a new thread, a project) with the side panel beside it, when files are open. With no
 * thread there is nothing for the panel to show but those files, read-only: no Changes, Browser or Activity tab, and
 * no composer. Without an open file the page fills the window as it always did.
 */
const fileDomId = (id: string) => `f${[...id].reduce((hash, char) => (hash * 31 + char.charCodeAt(0)) >>> 0, 7).toString(36)}`;

export function FilePanelAside({ files }: { files: FileTabId[] }) {
  const ideIntegrated = useUi((state) => state.ideIntegrated);
  const open = useUi((state) => state.panelOpen);
  const chosen = useUi((state) => state.panelTab);
  const width = useUi((state) => state.panelWidth);
  const closePanel = useUi((state) => state.closePanel);
  const closeTab = useUi((state) => state.closePanelTab);
  const openFileTab = useUi((state) => state.openFileTab);
  const layout = useLayoutWidth();
  const asideRef = useRef<HTMLElement>(null);
  const list = useRef<HTMLDivElement>(null);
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
  const closeWithFocus = (id: FileTabId) => {
    const at = files.indexOf(id);
    const neighbour = files[at + 1] ?? files[at - 1];
    const neighbourEl = neighbour
      ? list.current?.querySelector<HTMLElement>(`[data-tab="${CSS.escape(neighbour)}"] [role="tab"]`)
      : null;
    const active = document.activeElement;
    const shouldRestore = !active || active === document.body || Boolean(asideRef.current?.contains(active));
    const back = shouldRestore && neighbourEl ? captureFocusReturn(neighbourEl) : null;
    flushSync(() => closeTab(id));
    if (!shouldRestore) return;
    if (back) back.restore();
    else document.querySelector<HTMLElement>("[data-panel-toggle]")?.focus();
  };
  const onTabKey = (event: KeyboardEvent<HTMLDivElement>) => {
    const current = (event.target as HTMLElement).closest<HTMLElement>("[data-tab]")?.dataset.tab as FileTabId | undefined;
    if (!current) return;
    if (event.key === "Delete" || event.key === "Backspace") {
      event.preventDefault();
      closeWithFocus(current);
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
      <aside ref={asideRef} className="context" aria-label="Files" data-mode={mode} data-moves={!sheet && !readingDrawer ? "true" : undefined}
        style={!sheet && !readingDrawer ? { width: width ?? PANEL_DEFAULT, "--panel-request": `${width ?? PANEL_DEFAULT}px` } as CSSProperties : undefined}>
        {sheet || readingDrawer ? null : <PanelResizer />}
        {sheet ? <h1 className="sr-only">{tabOf(tab).label}</h1> : null}
        <PanelTabBar
          listRef={list}
          shown={files}
          active={tab}
          tabMeta={(id) => tabOf(id)}
          domId={fileDomId}
          panelPrefix="context-"
          onSelectTab={(id) => selectFile(id as FileTabId)}
          onCloseTab={(id) => closeWithFocus(id as FileTabId)}
          onTabKey={onTabKey}
          endControls={
            <IconButton label="Close side panel" onClick={closePanel}>
              <X size={14} aria-hidden />
            </IconButton>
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
  const order = useUi((state) => state.panelTabOrder);
  const files = order.filter(isFileTab);
  const layout = useLayoutWidth();
  const shown = !ideIntegrated && open && files.length > 0;
  if (!shown) return <>{children}</>;
  const sheet = !ideIntegrated && layout === "phone";
  return (
    <div className="thread-layout">
      <div className="thread-main" hidden={sheet}>
        {children}
      </div>
      <FilePanelAside files={files} />
    </div>
  );
}
