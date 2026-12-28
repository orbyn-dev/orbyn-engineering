import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  ArrowLeft,
  Check,
  ChevronDown,
  FolderOpen,
  GitBranch,
  MessageSquare,
  PanelLeft,
  RotateCw,
  Search,
  SquareTerminal,
} from "lucide-react";
import { isMacClient } from "../../../lib/platform";
import type { LayoutWidth } from "../../../lib/useLayout";
import { useIdeMode } from "../ideModeStore";
import { formatCheckoutPill } from "./chromeTypes";
import "./ideChrome.css";

interface CodeTopBarProps {
  layout: LayoutWidth;
  narrow?: boolean;
}

export function CodeTopBar({ layout, narrow = false }: CodeTopBarProps) {
  const chrome = useIdeMode((state) => state.chrome);
  const projectName = useIdeMode((state) => state.projectName);
  const backToChat = useIdeMode((state) => state.backToChat);
  const threadOpen = useIdeMode((state) => state.localDock === "docked");
  const toggleThreadDock = useIdeMode((state) => state.toggleThreadDock);
  const setMode = useIdeMode((state) => state.setMode);

  const [switcherOpen, setSwitcherOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  const restoreFocusRafRef = useRef<number | null>(null);
  const [popoverPos, setPopoverPos] = useState<{ left: number; top: number } | null>(null);

  const isNarrow = narrow || layout === "phone" || layout === "small";
  const mac = isMacClient();
  const pill = formatCheckoutPill({
    projectName: chrome?.projectName ?? projectName,
    branch: chrome?.branch ?? null,
    repoName: chrome?.repoName,
    worktreeName: chrome?.worktreeName,
    isMainWorktree: chrome?.isMainWorktree ?? true,
    repoCount: chrome?.repos.length ?? 0,
  });

  const computePopoverPos = useCallback(() => {
    const rect = triggerRef.current?.getBoundingClientRect();
    const vw = typeof window !== "undefined" ? window.innerWidth : 1024;
    const left = Math.max(8, Math.min(rect?.left ?? 12, vw - 276));
    const top = (rect?.bottom ?? 40) + 6;
    return { left, top };
  }, []);

  useEffect(
    () => () => {
      if (restoreFocusRafRef.current !== null) {
        cancelAnimationFrame(restoreFocusRafRef.current);
      }
    },
    [],
  );

  const restoreTriggerFocus = useCallback(() => {
    if (restoreFocusRafRef.current !== null) {
      cancelAnimationFrame(restoreFocusRafRef.current);
    }
    restoreFocusRafRef.current = requestAnimationFrame(() => {
      restoreFocusRafRef.current = null;
      const active = document.activeElement;
      if (
        !active ||
        active === document.body ||
        active === document.documentElement ||
        !active.isConnected
      ) {
        triggerRef.current?.focus();
      }
    });
  }, []);

  useEffect(() => {
    if (!switcherOpen) return;
    const focusRaf = requestAnimationFrame(() => {
      popoverRef.current?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
    });
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (popoverRef.current?.contains(target) || triggerRef.current?.contains(target)) return;
      setSwitcherOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      setSwitcherOpen(false);
      triggerRef.current?.focus();
    };
    const onResize = () => setPopoverPos(computePopoverPos());
    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("resize", onResize);
    return () => {
      cancelAnimationFrame(focusRaf);
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("resize", onResize);
    };
  }, [switcherOpen, computePopoverPos]);

  const toggleSwitcher = () => {
    if (!chrome?.projectId) {
      chrome?.switchFolder();
      return;
    }
    if (switcherOpen) {
      setSwitcherOpen(false);
      return;
    }
    setPopoverPos(computePopoverPos());
    setSwitcherOpen(true);
  };

  const quickOpenShortcut = mac ? "⌘P" : "Ctrl+P";
  const explorerShortcut = mac ? "⌘B" : "Ctrl+B";
  const terminalShortcut = mac ? "⌘J" : "Ctrl+J";
  const threadShortcut = mac ? "⌘⌥B" : "Ctrl+Alt+B";
  const openFolderShortcut = mac ? "⌘O" : "Ctrl+O";

  const pillAriaLabel = [pill.project, pill.branch, pill.badge].filter(Boolean).join(" · ");

  return (
    <>
      <div className="code-topbar-start">
        {backToChat ? (
          <button
            type="button"
            className="code-topbar-back"
            onClick={() => void setMode("ade")}
            title="Return to Chat"
          >
            <ArrowLeft size={13} aria-hidden />
            <span className="code-topbar-back-label">Back to Chat</span>
          </button>
        ) : null}
        <button
          ref={triggerRef}
          type="button"
          className="code-checkout-pill"
          aria-haspopup={chrome?.projectId ? "dialog" : undefined}
          aria-expanded={chrome?.projectId ? switcherOpen : undefined}
          aria-label={pillAriaLabel}
          title={chrome?.projectPath ?? pill.project}
          onClick={toggleSwitcher}
        >
          <FolderOpen size={13} className="code-checkout-icon" aria-hidden />
          <span className="code-checkout-project">{pill.project}</span>
          {pill.branch ? (
            <>
              <span className="code-checkout-sep" aria-hidden>·</span>
              <span className="code-checkout-branch">{pill.branch}</span>
            </>
          ) : null}
          {pill.badge ? <span className="code-checkout-badge">{pill.badge}</span> : null}
          <ChevronDown size={12} className="code-checkout-chev" aria-hidden />
        </button>
      </div>

      <div className="code-topbar-center">
        <button
          type="button"
          className="code-quick-open"
          aria-label="Quick open"
          title={`Quick open (${quickOpenShortcut})`}
          disabled={!chrome?.projectId}
          onClick={() => chrome?.openQuickOpen()}
        >
          <Search size={13} aria-hidden />
          <span className="code-quick-open-label">Quick open</span>
          <kbd className="code-quick-open-kbd">{quickOpenShortcut}</kbd>
        </button>
        {!isNarrow ? (
          <div className="code-pane-toggles" role="group" aria-label="Workspace panes">
            <button
              type="button"
              className="code-pane-toggle"
              aria-label="Toggle Explorer"
              aria-pressed={Boolean(chrome?.explorerOpen)}
              title={`Explorer (${explorerShortcut})`}
              disabled={!chrome?.projectId}
              onClick={() => chrome?.toggleExplorer()}
            >
              <PanelLeft size={14} aria-hidden />
            </button>
            <button
              type="button"
              className="code-pane-toggle"
              aria-label="Toggle Terminal"
              aria-pressed={Boolean(chrome?.terminalOpen)}
              title={
                chrome?.browserReadOnly
                  ? "Terminals require the Orbyn desktop app."
                  : `Terminal (${terminalShortcut})`
              }
              disabled={!chrome?.projectId || Boolean(chrome?.browserReadOnly)}
              onClick={() => chrome?.toggleTerminal()}
            >
              <SquareTerminal size={14} aria-hidden />
            </button>
            <button
              type="button"
              className="code-pane-toggle"
              aria-label="Toggle Chat"
              aria-pressed={threadOpen}
              title={`Chat (${threadShortcut})`}
              onClick={() => toggleThreadDock()}
            >
              <MessageSquare size={14} aria-hidden />
            </button>
          </div>
        ) : null}
      </div>

      {switcherOpen && chrome && popoverPos && typeof document !== "undefined"
        ? createPortal(
            <div
              ref={popoverRef}
              role="dialog"
              aria-label="Switch folder or checkout"
              data-popover-root
              className="native-popover-surface code-switcher-popover"
              style={{ left: popoverPos.left, top: popoverPos.top }}
            >
              <div className="code-switcher-section">
                <button
                  type="button"
                  className="code-switcher-item"
                  onClick={() => {
                    setSwitcherOpen(false);
                    chrome.switchFolder();
                  }}
                >
                  <FolderOpen size={14} aria-hidden />
                  <span className="code-switcher-item-copy">Switch folder…</span>
                  <span className="code-switcher-kbd">{openFolderShortcut}</span>
                </button>
                <button
                  type="button"
                  className="code-switcher-item"
                  onClick={() => {
                    setSwitcherOpen(false);
                    chrome.refreshCheckout();
                    restoreTriggerFocus();
                  }}
                >
                  <RotateCw size={14} aria-hidden />
                  <span className="code-switcher-item-copy">Refresh checkout</span>
                </button>
              </div>

              {chrome.repos.length > 1 ? (
                <>
                  <div className="code-switcher-divider" role="separator" />
                  <div className="code-switcher-section">
                    <div className="code-switcher-heading">Repositories</div>
                    {chrome.repos.map((repo) => {
                      const selected = (chrome.repoId ?? chrome.projectId) === repo.id;
                      return (
                        <button
                          key={repo.id}
                          type="button"
                          className="code-switcher-item"
                          disabled={repo.disabled}
                          data-selected={selected ? "true" : undefined}
                          onClick={() => {
                            setSwitcherOpen(false);
                            chrome.selectRepo(repo.id === chrome.projectId ? undefined : repo.id);
                            restoreTriggerFocus();
                          }}
                        >
                          <span className="code-switcher-check" aria-hidden>
                            {selected ? <Check size={13} /> : null}
                          </span>
                          <span className="code-switcher-item-copy">{repo.name}</span>
                        </button>
                      );
                    })}
                  </div>
                </>
              ) : null}

              {chrome.checkouts.length > 1 ? (
                <>
                  <div className="code-switcher-divider" role="separator" />
                  <div className="code-switcher-section">
                    <div className="code-switcher-heading">Checkouts</div>
                    {chrome.checkouts.map((checkout) => {
                      const selected = chrome.worktreeId === checkout.id;
                      const meta = [
                        checkout.branch ?? checkout.path,
                        checkout.readOnlyReason === "missing"
                          ? "Missing"
                          : checkout.readOnlyReason === "locked"
                            ? "Locked"
                            : "",
                      ]
                        .filter(Boolean)
                        .join(" · ");
                      return (
                        <button
                          key={checkout.id}
                          type="button"
                          className="code-switcher-item"
                          disabled={checkout.disabled}
                          data-selected={selected ? "true" : undefined}
                          onClick={() => {
                            setSwitcherOpen(false);
                            chrome.selectCheckout(checkout.id);
                            restoreTriggerFocus();
                          }}
                        >
                          <span className="code-switcher-check" aria-hidden>
                            {selected ? <Check size={13} /> : <GitBranch size={12} />}
                          </span>
                          <span className="code-switcher-item-copy">
                            <span>{checkout.name}</span>
                            {meta ? <span className="code-switcher-item-meta">{meta}</span> : null}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </>
              ) : null}
            </div>,
            document.body,
          )
        : null}
    </>
  );
}
