import { Fragment, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { ChevronRight, Folder } from "lucide-react";
import type { ExplorerEntry } from "../../../generated/ExplorerEntry";
import { usePopover } from "../../../ui/usePopover";
import { FileTypeIcon } from "../../content";
import { ChangeLetter } from "../../workspace";
import { errorText, type CodeSession } from "../session/codeSession";

interface BreadcrumbBarProps {
  session: CodeSession;
  path: string;
  onOpenFile(path: string): void;
  onRevealFolder?(folder: string): void;
  actions?: React.ReactNode;
}

interface OpenDropdown {
  index: number;
  folder: string;
  highlightPath: string;
}

function ancestorFolders(path: string): string[] {
  const parts = path.split("/").filter(Boolean);
  return parts.map((_, idx) => parts.slice(0, idx + 1).join("/"));
}

export function BreadcrumbBar({
  session,
  path,
  onOpenFile,
  onRevealFolder,
  actions,
}: BreadcrumbBarProps) {
  const parts = path.split("/").filter(Boolean);
  const [dropdown, setDropdown] = useState<OpenDropdown | null>(null);
  const [entries, setEntries] = useState<ExplorerEntry[] | null>(null);
  const [error, setError] = useState("");
  const [coords, setCoords] = useState({ top: 0, left: 0 });
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  const close = () => {
    setDropdown(null);
    setEntries(null);
    setError("");
  };

  const { dismiss } = usePopover({
    kind: "menu",
    root: menuRef,
    trigger: () => triggerRef.current ?? undefined,
    active: Boolean(dropdown),
    onClose: close,
  });

  useEffect(() => {
    if (!dropdown) return;
    if (typeof session.api.tree !== "function") {
      setEntries([]);
      return;
    }
    const abort = new AbortController();
    setEntries(null);
    setError("");
    void session.api.tree(dropdown.folder, abort.signal, "", false).then(
      (tree) => {
        if (!abort.signal.aborted) setEntries(tree.entries);
      },
      (failure) => {
        if (!abort.signal.aborted) setError(errorText(failure));
      },
    );
    return () => abort.abort();
  }, [session, dropdown]);

  useLayoutEffect(() => {
    if (!dropdown || !triggerRef.current) return;
    const rect = triggerRef.current.getBoundingClientRect();
    const maxLeft = Math.max(8, window.innerWidth - 260);
    setCoords({
      top: Math.min(rect.bottom + 4, Math.max(8, window.innerHeight - 240)),
      left: Math.min(Math.max(8, rect.left), maxLeft),
    });
  }, [dropdown]);

  useEffect(() => {
    if (!dropdown || !entries || error) return;
    const menu = menuRef.current;
    if (!menu) return;
    const preferred =
      menu.querySelector<HTMLButtonElement>('[role="menuitem"][data-selected="true"]:not(:disabled)')
      ?? menu.querySelector<HTMLButtonElement>('[role="menuitem"]:not(:disabled)');
    preferred?.focus();
  }, [dropdown, entries, error]);

  const toggleSegment = (idx: number, button: HTMLButtonElement) => {
    if (dropdown?.index === idx) {
      close();
      return;
    }
    triggerRef.current = button;
    const isFile = idx === parts.length - 1;
    const folder = isFile ? parts.slice(0, -1).join("/") : parts.slice(0, idx + 1).join("/");
    const highlightPath = isFile ? path : parts.slice(0, idx + 2).join("/");
    setDropdown({ index: idx, folder, highlightPath });
  };

  const handleMenuKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const items = [...(menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)') ?? [])];
    if (items.length === 0) return;
    const currentIdx = items.indexOf(document.activeElement as HTMLButtonElement);
    if (event.key === "ArrowDown") {
      event.preventDefault();
      items[(currentIdx + 1 + items.length) % items.length]?.focus();
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      items[(currentIdx - 1 + items.length) % items.length]?.focus();
    } else if (event.key === "Home") {
      event.preventDefault();
      items[0]?.focus();
    } else if (event.key === "End") {
      event.preventDefault();
      items[items.length - 1]?.focus();
    }
  };

  if (parts.length <= 1 && !actions) return null;

  return (
    <div className="code-crumb" aria-label="Breadcrumb">
      <nav className="code-crumb-nav" aria-label="File path">
        {parts.map((part, idx) => {
          const isFile = idx === parts.length - 1;
          const isOpen = dropdown?.index === idx;
          return (
            <Fragment key={`${idx}-${part}`}>
              {idx > 0 && <ChevronRight size={12} className="code-crumb-sep" aria-hidden="true" />}
              <button
                type="button"
                className="code-crumb-seg"
                data-current={isFile ? "true" : undefined}
                aria-haspopup="menu"
                aria-expanded={isOpen}
                onClick={(event) => toggleSegment(idx, event.currentTarget)}
              >
                {isFile && <FileTypeIcon path={path} size={13} className="code-crumb-icon" />}
                <span>{part}</span>
              </button>
            </Fragment>
          );
        })}
      </nav>
      {actions && <div className="code-crumb-actions">{actions}</div>}
      {dropdown && createPortal(
        <div
          ref={menuRef}
          role="menu"
          aria-label={dropdown.folder || "Checkout root"}
          className="native-popover-surface code-crumb-popover"
          style={{ top: coords.top, left: coords.left }}
          onKeyDown={handleMenuKeyDown}
        >
          {error && <p className="code-crumb-empty" role="alert">{error}</p>}
          {!error && entries === null && <p className="code-crumb-empty" role="status">Loading…</p>}
          {!error && entries && entries.length === 0 && <p className="code-crumb-empty">Empty folder</p>}
          {!error && entries && entries.map((entry) => {
            const isDir = entry.kind === "directory";
            const unavailable = entry.kind === "symlink" || entry.change === "deleted";
            const selected = entry.path === dropdown.highlightPath;
            return (
              <button
                key={entry.path}
                type="button"
                role="menuitem"
                className="code-crumb-item"
                data-selected={selected ? "true" : undefined}
                disabled={unavailable}
                onClick={() => {
                  dismiss("select");
                  if (isDir) {
                    const nextExpanded = ancestorFolders(entry.path);
                    session.store.setState((s) => ({
                      tool: "Explorer",
                      expanded: [...new Set([...s.expanded, ...nextExpanded])],
                    }));
                    onRevealFolder?.(entry.path);
                  } else {
                    onOpenFile(entry.path);
                  }
                }}
              >
                {isDir
                  ? <Folder size={13} className="code-crumb-icon" aria-hidden="true" />
                  : <FileTypeIcon path={entry.path} size={13} className="code-crumb-icon" />}
                <span className="code-crumb-item-name">{entry.name}</span>
                {entry.change && <ChangeLetter change={entry.change} />}
              </button>
            );
          })}
        </div>,
        document.body,
      )}
    </div>
  );
}
