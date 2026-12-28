import {
  Check,
  Eraser,
  Maximize2,
  Minimize2,
  Pencil,
  Plus,
  Search,
  SquareTerminal,
  X,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState, type KeyboardEvent } from "react";
import type { TerminalInfo } from "../../../generated/TerminalInfo";
import { isMacClient } from "../../../lib/platform";
import { toFailure } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { Button, IconButton } from "../../../ui/controls";
import {
  formatTerminalCwd,
  LocalhostPreviewPill,
  TerminalSearch,
  type TerminalSearchControls,
} from "../../panels";
import { codeRoots, type CodeRoot } from "../api";
import { rootKey, sessionFor, type CodeSession } from "../session/codeSession";
import {
  estimateTerminalSize,
  formatExitLabel,
  readStoredTerminalId,
  writeStoredTerminalId,
} from "./codeTerminalProtocol";
import { CodeTerminalView, type CodeTerminalHandle } from "./CodeTerminalView";
import "./CodeTerminal.css";

export interface CodeTerminalProps {
  root: CodeRoot;
  onClose(): void;
  readOnly?: boolean;
  cwd?: string;
  onOpenFileLink?(path: string, line: number, column: number): void;
}

export function CodeTerminal({ root, ...props }: CodeTerminalProps) {
  const key = rootKey(root);
  return <Sessions key={key} checkoutKey={key} session={sessionFor(root)} {...props} />;
}

interface SessionsProps extends Omit<CodeTerminalProps, "root"> {
  checkoutKey: string;
  session: CodeSession;
}

function Sessions({ checkoutKey, session, onClose, readOnly, cwd, onOpenFileLink }: SessionsProps) {
  const { api, store } = session;
  const fontSize = useUi((state) => state.typography.terminalSize);
  const [rows, setRows] = useState<TerminalInfo[]>([]);
  const [id, select] = useState<string | undefined>(
    () => store.getState().terminalId ?? readStoredTerminalId(checkoutKey),
  );
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState("");
  const [expanded, setExpanded] = useState(false);
  const [searching, setSearching] = useState(false);
  const [searchFocus, setSearchFocus] = useState(0);
  const [searchControls, setSearchControls] = useState<TerminalSearchControls | null>(null);
  const [loopbackUrls, setLoopbackUrls] = useState<string[]>([]);
  const [forcedObserve, setForcedObserve] = useState(false);
  const [reload, setReload] = useState(0);

  const bodyRef = useRef<HTMLDivElement>(null);
  const headRef = useRef<HTMLDivElement>(null);
  const tabListRef = useRef<HTMLDivElement>(null);
  const renameInputRef = useRef<HTMLInputElement>(null);
  const renameHandledRef = useRef(false);
  const focusRafRef = useRef<number | null>(null);
  const mutatingRef = useRef(false);
  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  const handleRef = useRef<CodeTerminalHandle | null>(null);

  const current = rows.find((item) => item.id === id) ?? rows[0];
  const activeId = current?.id;

  // Remember only a selection confirmed by this checkout's list, and forget stale/missing IDs.
  useEffect(() => {
    if (!activeId && (busy || error)) return;
    if (store.getState().terminalId !== activeId) store.setState({ terminalId: activeId });
    writeStoredTerminalId(checkoutKey, activeId);
  }, [store, checkoutKey, activeId, busy, error]);

  useEffect(() => {
    const controller = new AbortController();
    api
      .terminals(controller.signal)
      .then(
        (list) => {
          if (!controller.signal.aborted) {
            setRows(list);
            setError("");
          }
        },
        (failure: unknown) => {
          if (!controller.signal.aborted) setError(toFailure(failure).message);
        },
      )
      .finally(() => {
        if (!controller.signal.aborted) setBusy(false);
      });
    return () => controller.abort();
  }, [api, reload]);

  // Focus & select inline rename input when entering rename mode.
  useEffect(() => {
    if (!renamingId) return;
    renameHandledRef.current = false;
    renameInputRef.current?.focus();
    renameInputRef.current?.select();
  }, [renamingId]);

  useEffect(
    () => () => {
      if (focusRafRef.current !== null) cancelAnimationFrame(focusRafRef.current);
    },
    [],
  );

  const focusTabById = useCallback((targetId: string) => {
    if (focusRafRef.current !== null) cancelAnimationFrame(focusRafRef.current);
    focusRafRef.current = requestAnimationFrame(() => {
      focusRafRef.current = null;
      const active = document.activeElement;
      if (
        active &&
        active !== document.body &&
        active !== document.documentElement &&
        active.isConnected &&
        !tabListRef.current?.contains(active)
      ) {
        return;
      }
      const tabs = tabListRef.current?.querySelectorAll<HTMLElement>('[role="tab"]');
      if (!tabs || tabs.length === 0) return;
      const match = Array.from(tabs).find((tab) => tab.dataset.terminalId === targetId);
      (match ?? tabs[0])?.focus();
    });
  }, []);

  // Reset search bar and observe override when switching active terminal tabs.
  useEffect(() => {
    setSearching(false);
    setLoopbackUrls([]);
    setForcedObserve(false);
  }, [activeId]);

  const runMutation = useCallback(
    async (action: () => Promise<void>): Promise<boolean> => {
      if (mutatingRef.current || busy || readOnly) return false;
      mutatingRef.current = true;
      setBusy(true);
      setError("");
      try {
        await action();
        return true;
      } catch (failure) {
        setError(toFailure(failure).message);
        return false;
      } finally {
        mutatingRef.current = false;
        setBusy(false);
      }
    },
    [busy, readOnly],
  );

  const create = useCallback(() => {
    const size = estimateTerminalSize(
      bodyRef.current?.clientWidth ?? 0,
      bodyRef.current?.clientHeight ?? 0,
      fontSize,
    );
    void runMutation(async () => {
      const created = await api.openTerminal(size);
      setRows((list) => [...list, created]);
      select(created.id);
    });
  }, [api, fontSize, runMutation]);

  const closeTab = useCallback(
    (target: TerminalInfo): Promise<boolean> =>
      runMutation(async () => {
        await api.closeTerminal(target.id);
        const list = rowsRef.current;
        const index = list.findIndex((item) => item.id === target.id);
        const next = list.filter((item) => item.id !== target.id);
        setRows(next);
        if (target.id === activeId) {
          const fallback = next[Math.min(Math.max(0, index), next.length - 1)]?.id;
          select(fallback);
        }
        if (renamingId === target.id) setRenamingId(null);
      }),
    [api, activeId, renamingId, runMutation],
  );

  const closeTabWithFocus = useCallback(
    (target: TerminalInfo, index: number) => {
      void closeTab(target).then((closed) => {
        if (!closed) return;
        if (focusRafRef.current !== null) cancelAnimationFrame(focusRafRef.current);
        focusRafRef.current = requestAnimationFrame(() => {
          focusRafRef.current = null;
          const active = document.activeElement;
          if (
            active &&
            active !== document.body &&
            active !== document.documentElement &&
            active.isConnected &&
            !bodyRef.current?.contains(active) &&
            !headRef.current?.contains(active)
          ) {
            return;
          }
          const tabs = tabListRef.current?.querySelectorAll<HTMLElement>('[role="tab"]');
          if (tabs && tabs.length > 0) {
            tabs[Math.min(Math.max(0, index), tabs.length - 1)]?.focus();
          } else {
            headRef.current?.querySelector<HTMLElement>('[aria-label="New terminal"]')?.focus();
          }
        });
      });
    },
    [closeTab],
  );

  const startRename = (target: TerminalInfo) => {
    if (mutatingRef.current || busy || readOnly) return;
    renameHandledRef.current = false;
    setRenamingId(target.id);
    setRenameDraft(target.title);
  };

  const commitRename = (target: TerminalInfo, restoreFocus = false) => {
    if (renameHandledRef.current) return;
    renameHandledRef.current = true;
    const nextTitle = renameDraft.trim();
    setRenamingId(null);
    if (restoreFocus) focusTabById(target.id);
    if (!nextTitle || nextTitle === target.title) return;
    void runMutation(async () => {
      const updated = await api.renameTerminal(target.id, { title: nextTitle });
      setRows((list) => list.map((item) => (item.id === target.id ? updated : item)));
    });
  };

  const cancelRename = (targetId: string) => {
    renameHandledRef.current = true;
    setRenamingId(null);
    focusTabById(targetId);
  };

  const checkCheckoutLocked = useCallback(
    async (signal?: AbortSignal): Promise<boolean> => {
      const response = await codeRoots(session.root.projectId, session.root.repoId, signal);
      const worktree = response?.worktrees?.find((item) => item.id === session.root.worktreeId);
      if (!worktree) return false;
      return (
        worktree.read_only ||
        worktree.threads.some((thread) => thread.running) ||
        (Boolean(worktree.checkout_revision) && worktree.checkout_revision !== session.root.revision)
      );
    },
    [session.root],
  );

  const openSearch = useCallback(() => {
    if (!current) return;
    setSearching(true);
    setSearchFocus((value) => value + 1);
  }, [current]);

  const closeSearch = useCallback(() => {
    setSearching(false);
    handleRef.current?.focus();
  }, []);

  const handleExit = useCallback((exitedId: string, exitCode: number | null) => {
    setRows((list) =>
      list.map((item) =>
        item.id === exitedId ? { ...item, alive: false, exit_code: exitCode } : item,
      ),
    );
  }, []);

  const handleContainerKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.defaultPrevented || event.altKey || event.shiftKey) return;
    const mac = isMacClient();
    const primaryMod = mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
    if (primaryMod && event.key.toLowerCase() === "f" && current) {
      event.preventDefault();
      openSearch();
    }
  };

  const handleTabKeyDown = (event: KeyboardEvent<HTMLButtonElement>, item: TerminalInfo, index: number) => {
    if (event.metaKey || event.ctrlKey || event.altKey || event.nativeEvent.isComposing) return;
    if (event.key === "F2" && !readOnly && !busy) {
      event.preventDefault();
      startRename(item);
      return;
    }
    if (event.key === "Delete" && !readOnly && !busy) {
      event.preventDefault();
      closeTabWithFocus(item, index);
      return;
    }
    const nextIndex =
      event.key === "Home"
        ? 0
        : event.key === "End"
          ? rows.length - 1
          : event.key === "ArrowLeft"
            ? (index + rows.length - 1) % rows.length
            : event.key === "ArrowRight"
              ? (index + 1) % rows.length
              : -1;
    if (nextIndex < 0) return;
    event.preventDefault();
    const target = rows[nextIndex];
    if (target) {
      select(target.id);
      tabListRef.current?.querySelectorAll<HTMLElement>('[role="tab"]')[nextIndex]?.focus();
    }
  };

  const fullCwd = current?.cwd ?? cwd;
  const cwdLabel = formatTerminalCwd(fullCwd);

  return (
    <section
      className="code-pty"
      aria-label="Terminal"
      data-expanded={expanded || undefined}
      onKeyDown={handleContainerKeyDown}
    >
      <div className="code-pty-head" ref={headRef}>
        {rows.length > 0 ? (
          <div className="code-pty-tabs" role="tablist" aria-label="Open terminals" ref={tabListRef}>
            {rows.map((item, index) => {
              const selected = item.id === current?.id;
              const isRenaming = renamingId === item.id;
              const exitedText = item.alive ? "" : formatExitLabel(item.exit_code);
              const tabAriaLabel = exitedText ? `${item.title} · ${exitedText}` : item.title;
              return (
                <div
                  key={item.id}
                  className="code-pty-tab"
                  data-selected={selected || undefined}
                  data-exited={!item.alive || undefined}
                >
                  {isRenaming ? (
                    <form
                      className="code-pty-rename-form"
                      onSubmit={(event) => {
                        event.preventDefault();
                        commitRename(item, true);
                      }}
                    >
                      <input
                        ref={renameInputRef}
                        className="code-pty-rename-input"
                        aria-label="Terminal name"
                        value={renameDraft}
                        maxLength={80}
                        onChange={(event) => setRenameDraft(event.target.value)}
                        onBlur={() => commitRename(item, false)}
                        onKeyDown={(event) => {
                          if (event.key === "Escape") {
                            event.preventDefault();
                            event.stopPropagation();
                            cancelRename(item.id);
                          }
                        }}
                      />
                    </form>
                  ) : (
                    <>
                      <button
                        type="button"
                        role="tab"
                        data-terminal-id={item.id}
                        aria-selected={selected}
                        aria-label={tabAriaLabel}
                        title={tabAriaLabel}
                        tabIndex={selected ? 0 : -1}
                        onClick={() => select(item.id)}
                        onDoubleClick={() => startRename(item)}
                        onKeyDown={(event) => handleTabKeyDown(event, item, index)}
                      >
                        <span className="code-pty-tab-icon" aria-hidden>
                          {item.alive ? (
                            <SquareTerminal size={13} />
                          ) : item.exit_code === 0 ? (
                            <Check size={12} />
                          ) : (
                            <X size={12} className="code-pty-failed" />
                          )}
                        </span>
                        <span className="code-pty-tab-title">{item.title}</span>
                        {!item.alive ? (
                          <span className="code-pty-exited-badge">Exited</span>
                        ) : null}
                      </button>
                      {!readOnly ? (
                        <button
                          type="button"
                          className="code-pty-tab-close"
                          tabIndex={-1}
                          aria-label={`Close ${item.title}`}
                          title={`Close ${item.title}`}
                          disabled={busy}
                          onClick={() => closeTab(item)}
                        >
                          <X size={11} aria-hidden />
                        </button>
                      ) : null}
                    </>
                  )}
                </div>
              );
            })}
          </div>
        ) : (
          <span className="code-pty-label">Terminal</span>
        )}
        {!readOnly ? (
          <IconButton
            className="code-pty-add"
            label="New terminal"
            disabled={busy}
            onClick={create}
          >
            <Plus size={14} aria-hidden />
          </IconButton>
        ) : null}
        <div className="code-pty-spacer" />
        <div className="code-pty-meta">
          {!readOnly && !forcedObserve && loopbackUrls.length > 0 ? (
            <LocalhostPreviewPill urls={loopbackUrls} />
          ) : null}
          {cwdLabel ? (
            <span className="code-pty-cwd" title={fullCwd}>
              {cwdLabel}
            </span>
          ) : null}
          {readOnly || forcedObserve ? <span className="code-pty-readonly">Read only</span> : null}
        </div>
        <div className="code-pty-actions">
          {current && !readOnly ? (
            <IconButton
              label="Rename terminal"
              disabled={busy || renamingId !== null}
              onClick={() => startRename(current)}
            >
              <Pencil size={13} aria-hidden />
            </IconButton>
          ) : null}
          {current ? (
            <>
              <IconButton
                label="Search terminal"
                pressed={searching}
                onClick={() => (searching ? closeSearch() : openSearch())}
              >
                <Search size={13} aria-hidden />
              </IconButton>
              <IconButton
                label="Clear terminal"
                onClick={() => handleRef.current?.clear()}
              >
                <Eraser size={13} aria-hidden />
              </IconButton>
            </>
          ) : null}
          <IconButton
            className="code-pty-maximize"
            label={expanded ? "Restore terminal" : "Maximize terminal"}
            onClick={() => setExpanded((value) => !value)}
          >
            {expanded ? <Minimize2 size={13} aria-hidden /> : <Maximize2 size={13} aria-hidden />}
          </IconButton>
          <IconButton label="Hide terminal" onClick={onClose}>
            <X size={14} aria-hidden />
          </IconButton>
        </div>
      </div>

      {error ? (
        <div className="code-pty-banner code-pty-banner-error" role="alert">
          <span className="code-pty-banner-text">{error}</span>
          <span className="code-pty-banner-actions">
            <Button
              small
              disabled={busy}
              onClick={() => {
                setBusy(true);
                setRenamingId(null);
                setReload((value) => value + 1);
              }}
            >
              Refresh sessions
            </Button>
          </span>
        </div>
      ) : null}

      {searching && current ? (
        <TerminalSearch
          controls={searchControls}
          focusSignal={searchFocus}
          onClose={closeSearch}
        />
      ) : null}

      <div className="code-pty-body" ref={bodyRef}>
        {current ? (
          <CodeTerminalView
            key={current.id}
            api={api}
            session={current}
            observe={Boolean(readOnly)}
            cwd={cwd}
            readOnly={readOnly}
            onExit={handleExit}
            onRunAgain={create}
            onCloseTab={() => closeTabWithFocus(current, rows.findIndex((item) => item.id === current.id))}
            onOpenSearch={openSearch}
            onOpenFileLink={onOpenFileLink}
            onCheckCheckoutLocked={checkCheckoutLocked}
            onForcedObserveChange={setForcedObserve}
            onLoopbackUrlsChange={setLoopbackUrls}
            onControlsReady={setSearchControls}
            handleRef={handleRef}
          />
        ) : !error ? (
          <div className="code-pty-empty">
            {busy ? (
              "Loading terminals…"
            ) : readOnly ? (
              "No terminals to observe"
            ) : (
              <Button small onClick={create}>
                Start terminal
              </Button>
            )}
          </div>
        ) : null}
      </div>
    </section>
  );
}
