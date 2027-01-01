import { useCallback, useEffect, useMemo, useRef, useState, type DragEvent, type MouseEvent } from "react";
import { Columns2, Plus, Save, X } from "lucide-react";
import { canSendPersonKey } from "../../../api/personKey";
import { IconButton } from "../../../ui/controls";
import { ContextMenu, type ContextMenuPosition, type ContextMenuSection } from "../../../ui/native";
import { FileTypeIcon } from "../../content";
import { copyTextToClipboard, joinCheckoutPath } from "../editor/editorMenu";
import { dirty, type CodeSession, type Document } from "../session/codeSession";
import {
  closeOtherTabs,
  closeSavedTabs,
  closeTabsToRight,
  disambiguateTabLabels,
  reorderDocs,
  revealInFinder,
  scheduleTabCloseFocus,
} from "./tabUtils";
import "./ideWorkbench.css";

const TAB_MIME = "application/x-orbyn-ide-tab";

interface TabStripProps {
  session: CodeSession;
  docs: readonly Document[];
  current: Document | undefined;
  active: string | null;
  second: string | null;
  diffActive: boolean;
  narrow: boolean;
  blocked: boolean;
  locked: boolean;
  currentConflicted: boolean;
  canSplit: boolean;
  cwd: string;
  showQuickOpen?: boolean;
  onSelect(path: string): void;
  onClose(doc: Document): void;
  onTabsClosed?(): void;
  onOpenPicker(): void;
  onSave(): void;
  onToggleSplit(): void;
  onOpenInSplit(path: string): void;
}

export function TabStrip({
  session,
  docs,
  current,
  active,
  second,
  diffActive,
  narrow,
  blocked,
  locked,
  currentConflicted,
  canSplit,
  cwd,
  showQuickOpen = false,
  onSelect,
  onClose,
  onTabsClosed,
  onOpenPicker,
  onSave,
  onToggleSplit,
  onOpenInSplit,
}: TabStripProps) {
  const listRef = useRef<HTMLDivElement>(null);
  const menuAnchor = useRef<HTMLElement | null>(null);
  const [fadeLeft, setFadeLeft] = useState(false);
  const [fadeRight, setFadeRight] = useState(false);
  const [draggingPath, setDraggingPath] = useState<string | null>(null);
  const draggingRef = useRef<string | null>(null);
  const dropTargetRef = useRef<{ path: string; side: "before" | "after" } | null>(null);
  const [dropTarget, setDropTarget] = useState<{ path: string; side: "before" | "after" } | null>(null);
  const [menu, setMenu] = useState<{ path: string; position: ContextMenuPosition } | null>(null);

  useEffect(() => {
    if (menu && !docs.some((item) => item.file.path === menu.path)) {
      setMenu(null);
      onTabsClosed?.();
    }
  }, [menu, docs, onTabsClosed]);

  const labels = useMemo(() => disambiguateTabLabels(docs.map((doc) => doc.file.path)), [docs]);

  const updateFades = useCallback(() => {
    const el = listRef.current;
    if (!el) return;
    const overflow = el.scrollWidth - el.clientWidth;
    setFadeLeft(el.scrollLeft > 2);
    setFadeRight(overflow > 2 && el.scrollLeft < overflow - 2);
  }, []);

  useEffect(() => {
    updateFades();
    const el = listRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(updateFades);
    observer.observe(el);
    return () => observer.disconnect();
  }, [docs.length, updateFades]);

  const currentTabPath = current?.file.path ?? active;
  useEffect(() => {
    const el = listRef.current;
    if (!el || !currentTabPath) return;
    const activeTab = el.querySelector<HTMLElement>('.code-tab[data-current="true"]');
    activeTab?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    updateFades();
  }, [currentTabPath, diffActive, updateFades]);

  useEffect(() => {
    const el = listRef.current;
    if (!el) return;
    const onWheel = (event: globalThis.WheelEvent) => {
      if (el.scrollWidth <= el.clientWidth) return;
      if (Math.abs(event.deltaY) > Math.abs(event.deltaX) && event.deltaY !== 0) {
        el.scrollLeft += event.deltaY;
        updateFades();
        event.preventDefault();
      }
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [updateFades]);

  const handleDragStart = (event: DragEvent<HTMLDivElement>, path: string) => {
    draggingRef.current = path;
    dropTargetRef.current = null;
    setDraggingPath(path);
    setDropTarget(null);
    event.dataTransfer.effectAllowed = "move";
    event.dataTransfer.setData(TAB_MIME, path);
  };

  const handleDragOver = (event: DragEvent<HTMLDivElement>, targetPath: string) => {
    const activeDrag = draggingRef.current ?? draggingPath;
    if (!activeDrag || activeDrag === targetPath || !event.dataTransfer.types.includes(TAB_MIME)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "move";
    const rect = event.currentTarget.getBoundingClientRect();
    const x = event.clientX;
    const side: "before" | "after" = rect.width === 0 || !Number.isFinite(x) || x <= rect.left + rect.width / 2 ? "before" : "after";
    dropTargetRef.current = { path: targetPath, side };
    setDropTarget((prev) => (prev?.path === targetPath && prev.side === side ? prev : { path: targetPath, side }));
  };

  const handleDrop = (event: DragEvent<HTMLDivElement>, targetPath: string) => {
    const fromPath = draggingRef.current || draggingPath || event.dataTransfer.getData(TAB_MIME);
    const activeDrop = dropTargetRef.current ?? dropTarget;
    const side = activeDrop?.path === targetPath ? activeDrop.side : "before";
    draggingRef.current = null;
    dropTargetRef.current = null;
    setDraggingPath(null);
    setDropTarget(null);
    if (!fromPath || fromPath === targetPath) return;
    event.preventDefault();
    event.stopPropagation();
    session.store.setState((state) => ({ docs: reorderDocs(state.docs, fromPath, targetPath, side) }));
  };

  const clearDrag = () => {
    draggingRef.current = null;
    dropTargetRef.current = null;
    setDraggingPath(null);
    setDropTarget(null);
  };

  const openContextMenu = (event: MouseEvent<HTMLDivElement>, doc: Document) => {
    event.preventDefault();
    menuAnchor.current = event.currentTarget;
    setMenu({ path: doc.file.path, position: { x: event.clientX, y: event.clientY } });
  };

  const menuSections: ContextMenuSection[] = useMemo(() => {
    if (!menu) return [];
    const { path } = menu;
    const idx = docs.findIndex((item) => item.file.path === path);
    const doc = idx >= 0 ? docs[idx] : undefined;
    if (!doc) return [];
    const hasOthersClean = docs.some((item) => item.file.path !== path && !dirty(item) && !item.saving);
    const hasRightClean = docs.slice(idx + 1).some((item) => !dirty(item) && !item.saving);
    const hasSavedClean = docs.some((item) => !dirty(item) && !item.saving);
    const canReveal = canSendPersonKey() && typeof session.api.openOutside === "function";
    return [
      {
        id: "close",
        items: [
          {
            id: "close",
            label: "Close",
            disabled: Boolean(doc.saving),
            onSelect: () => {
              const live = session.find(path);
              if (live) onClose(live);
            },
          },
          {
            id: "close-others",
            label: "Close Others",
            disabled: !hasOthersClean,
            onSelect: () => { if (closeOtherTabs(session, path)) onTabsClosed?.(); },
          },
          {
            id: "close-right",
            label: "Close to the Right",
            disabled: !hasRightClean,
            onSelect: () => { if (closeTabsToRight(session, path)) onTabsClosed?.(); },
          },
          {
            id: "close-saved",
            label: "Close Saved",
            disabled: !hasSavedClean,
            onSelect: () => { if (closeSavedTabs(session)) onTabsClosed?.(); },
          },
        ],
      },
      {
        id: "path",
        items: [
          {
            id: "copy-path",
            label: "Copy Path",
            onSelect: () => { void copyTextToClipboard(joinCheckoutPath(cwd, path), "Path copied"); },
          },
          {
            id: "copy-rel-path",
            label: "Copy Relative Path",
            onSelect: () => { void copyTextToClipboard(path, "Relative path copied"); },
          },
          {
            id: "reveal",
            label: "Reveal in Finder",
            disabled: !canReveal,
            onSelect: () => { void revealInFinder(session, path); },
          },
        ],
      },
      {
        id: "split",
        items: [
          {
            id: "open-split",
            label: "Open in Split",
            disabled: narrow || docs.length <= 1,
            onSelect: () => onOpenInSplit(path),
          },
        ],
      },
    ];
  }, [menu, docs, session, cwd, narrow, onClose, onTabsClosed, onOpenInSplit]);

  if (docs.length === 0 && !diffActive) return null;

  return (
    <div className="code-tabs" inert={blocked}>
      <div
        className="code-tablist-wrap"
        data-fade-left={fadeLeft ? "true" : undefined}
        data-fade-right={fadeRight ? "true" : undefined}
      >
        <div
          ref={listRef}
          className="code-tablist"
          role="tablist"
          aria-label="Open files"
          onScroll={updateFades}
        >
          {docs.map((doc, index) => {
            const path = doc.file.path;
            const isCurrent = !diffActive && current === doc;
            const isDirty = dirty(doc);
            const label = labels.get(path) ?? { name: path, dir: "" };
            const dropSide = dropTarget?.path === path ? dropTarget.side : undefined;
            return (
              <div
                className="code-tab"
                key={path}
                draggable
                data-current={isCurrent}
                data-dirty={isDirty || undefined}
                data-dragging={draggingPath === path ? "true" : undefined}
                data-drop-side={dropSide}
                onDragStart={(e) => handleDragStart(e, path)}
                onDragOver={(e) => handleDragOver(e, path)}
                onDragLeave={(e) => {
                  if (e.currentTarget.contains(e.relatedTarget as Node | null)) return;
                  if (dropTargetRef.current?.path === path) dropTargetRef.current = null;
                  setDropTarget((prev) => (prev?.path === path ? null : prev));
                }}
                onDrop={(e) => handleDrop(e, path)}
                onDragEnd={clearDrag}
                onContextMenu={(e) => openContextMenu(e, doc)}
                onMouseDown={(e) => { if (e.button === 1) e.preventDefault(); }}
                onAuxClick={(e) => {
                  if (e.button === 1) {
                    e.preventDefault();
                    onClose(doc);
                  }
                }}
              >
                <button
                  type="button"
                  role="tab"
                  aria-selected={isCurrent}
                  title={path}
                  tabIndex={(current ?? docs[0]) === doc ? 0 : -1}
                  aria-keyshortcuts="Delete"
                  onKeyDown={(event) => {
                    if (event.metaKey || event.ctrlKey || event.altKey || event.nativeEvent.isComposing) return;
                    const list = event.currentTarget.closest('[role="tablist"]');
                    if (event.key === "Delete") {
                      event.preventDefault();
                      const live = session.find(path);
                      onClose(live ?? doc);
                      if (!onTabsClosed && !live?.saving && (!live || !dirty(live))) {
                        scheduleTabCloseFocus(list?.closest<HTMLElement>(".code-area, .code-tabs") ?? null);
                      }
                      return;
                    }
                    const at = event.key === "Home" ? 0
                      : event.key === "End" ? docs.length - 1
                      : event.key === "ArrowLeft" ? (index + docs.length - 1) % docs.length
                      : event.key === "ArrowRight" ? (index + 1) % docs.length : -1;
                    if (at < 0) return;
                    event.preventDefault();
                    onSelect(docs[at]!.file.path);
                    list?.querySelectorAll<HTMLElement>('[role="tab"]')[at]?.focus();
                  }}
                  onDoubleClick={() => session.update(path, { pinned: true })}
                  onClick={() => onSelect(path)}
                >
                  <FileTypeIcon path={path} size={13} className="code-tab-icon" />
                  <span className="code-tab-name">{doc.pinned ? label.name : <em>{label.name}</em>}</span>
                  {label.dir && <span className="code-tab-dir">{label.dir}</span>}
                </button>
                <IconButton
                  tabIndex={-1}
                  className="code-tab-close"
                  disabled={doc.saving}
                  label={"Close " + path + (isDirty ? ", unsaved changes" : "")}
                  onClick={() => onClose(doc)}
                >
                  {isDirty && <span className="code-dot" aria-hidden="true" />}
                  <X size={13} className="code-tab-close-x" aria-hidden="true" />
                </IconButton>
              </div>
            );
          })}
        </div>
      </div>
      {showQuickOpen && (
        <IconButton label="Quick open" onClick={onOpenPicker}><Plus size={16} /></IconButton>
      )}
      <div className="code-space" />
      {current && !diffActive && (
        <IconButton
          label="Save file"
          busy={current.saving}
          disabled={locked || current.file.read_only || !dirty(current) || currentConflicted}
          onClick={onSave}
        >
          <Save size={15} />
        </IconButton>
      )}
      {!narrow && canSplit && (
        <IconButton label="Split editor" pressed={Boolean(second)} onClick={onToggleSplit}>
          <Columns2 size={15} />
        </IconButton>
      )}
      {menu && menuSections.length > 0 && (
        <ContextMenu
          open
          anchorRef={menuAnchor}
          position={menu.position}
          ariaLabel="Tab actions"
          onClose={() => setMenu(null)}
          sections={menuSections}
        />
      )}
    </div>
  );
}
