import { Check, Loader2, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../api/client";
import type { LimitsOverview } from "../../api/types";
import { limitsFailedAt, readLimits } from "../../lib/limitsStore";
import { useUi } from "../../product/state/ui";
import { useWaitingThreadIds } from "../../product/state/waitingThreads";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { Logo } from "../../product/ui/Logo";
import { StatusPill, UsageMeter, type StatusPillTone } from "../../ui/native";
import {
  buildPopoverGroups,
  extractPlanUsage,
  parsePlanUsageText,
  PLAN_USAGE_UNAVAILABLE,
  type PlanUsageView,
  type PopoverThreadItem,
} from "./model";
import { useQuickLauncher } from "./runtime";
import { DEFAULT_QUICK_LAUNCHER_SHORTCUT, quickLauncherShortcutText, type LauncherPlatform } from "./types";
import "./launcher.css";

export interface MenubarPopoverProps {
  /** Overrides platform shortcut glyphs (`⌘O` vs `Ctrl+O`); defaults to shell state or client platform. */
  platform?: LauncherPlatform;
  /** Overrides whether the global quick-launcher shortcut is registered. */
  shortcutRegistered?: boolean;
  /** Overrides plan usage text or loads live limits on open when omitted. */
  usageText?: string;
  loadLimits?: (signal?: AbortSignal) => Promise<LimitsOverview>;
  now?: number;
  onFocusThread?(threadId: string): void;
  onOpenOrbyn?(): void;
  onOpenQuickLauncher?(): void;
  onOpenSettings?(): void;
  onNewThread?(): void;
  onQuit?(): void;
}

const CHECKING_USAGE: PlanUsageView = {
  text: "Checking plan usage…",
  plan: null,
  usedPercent: null,
  resetsLabel: null,
};

function ThreadStatusGlyph({ item }: { item: PopoverThreadItem }) {
  if (item.kind === "needs") {
    return (
      <span className="menubar-glyph" data-kind="needs">
        <span className="menubar-dot" aria-label="Needs you" />
      </span>
    );
  }
  if (item.kind === "running") {
    return (
      <span className="menubar-glyph" data-kind="running">
        <Loader2 size={12} strokeWidth={2} className="spin" aria-label="Running" />
      </span>
    );
  }
  if (item.thread.last_run_state === "failed" || item.stateSummary === "Failed") {
    return (
      <span className="menubar-glyph" data-kind="failed">
        <X size={12} strokeWidth={2} aria-label="Failed" />
      </span>
    );
  }
  return (
    <span className="menubar-glyph" data-kind="finished">
      <Check size={12} strokeWidth={2} aria-label="Finished" />
    </span>
  );
}

function MenubarThreadSection({
  label,
  items,
  onSelect,
}: {
  label: string;
  items: readonly PopoverThreadItem[];
  onSelect: (threadId: string) => void;
}) {
  if (items.length === 0) return null;
  return (
    <>
      <div className="menubar-group-label">{label}</div>
      {items.map((item) => (
        <button
          key={item.thread.id}
          type="button"
          className="menubar-row"
          onClick={() => onSelect(item.thread.id)}
        >
          <ThreadStatusGlyph item={item} />
          <span className="menubar-row-body">
            <span className="menubar-row-title">{item.thread.title}</span>
            <span className="menubar-row-meta">{item.projectName} · {item.stateSummary}</span>
          </span>
          <span className="menubar-row-age">{item.age}</span>
        </button>
      ))}
    </>
  );
}

/**
 * Menu-bar popover (Pass 514 / Pass 613 `menubar-popover`, `menubar-popover-empty`, `quick-launcher-shortcut-failed`).
 * Lists Needs you, Running, and today's Finished (capped at 3) with zero in-popover approve/answer controls.
 */
export function MenubarPopover({
  platform: platformOverride,
  shortcutRegistered: registeredOverride,
  usageText: usageTextOverride,
  loadLimits,
  now,
  onFocusThread,
  onOpenOrbyn,
  onOpenQuickLauncher,
  onOpenSettings,
  onNewThread,
  onQuit,
}: MenubarPopoverProps) {
  const threadsMap = useWorkspace((state) => state.threads);
  const projects = useVisibleProjects() ?? [];
  const approvals = useWorkspace((state) => state.approvals.data);
  const terminalWaitingIds = useWaitingThreadIds();
  const draftProject = useUi((state) => state.draftProject);
  const launcherClient = useQuickLauncher((state) => state.client);
  const launcherState = useQuickLauncher((state) => state.state);
  const runAction = useQuickLauncher((state) => state.runAction);

  const [usage, setUsage] = useState<PlanUsageView>(() =>
    usageTextOverride !== undefined ? parsePlanUsageText(usageTextOverride) : CHECKING_USAGE,
  );
  const [retrying, setRetrying] = useState(false);
  const limitsAbortRef = useRef<AbortController | null>(null);
  const retryBtnRef = useRef<HTMLButtonElement | null>(null);
  const openOrbynRef = useRef<HTMLButtonElement | null>(null);
  const pendingRecoveryFocusRef = useRef(false);
  const retryingRef = useRef(false);

  const refreshLimits = useCallback((force = false) => {
    if (usageTextOverride !== undefined) {
      retryingRef.current = false;
      setRetrying(false);
      setUsage(parsePlanUsageText(usageTextOverride));
      return;
    }
    if (!force && retryingRef.current) return;
    if (force) {
      retryingRef.current = true;
      setRetrying(true);
    }
    limitsAbortRef.current?.abort();
    const controller = new AbortController();
    limitsAbortRef.current = controller;
    const fetchLimits = loadLimits
      ? () => loadLimits(controller.signal)
      : () => readLimits("overview", (forced) => api.limits(forced, controller.signal), { force, signal: controller.signal });
    void fetchLimits()
      .then((overview) => {
        if (controller.signal.aborted) return;
        const failed = !loadLimits && limitsFailedAt("overview") !== null;
        const next = failed ? PLAN_USAGE_UNAVAILABLE : extractPlanUsage(overview, now ?? Date.now());
        if (document.activeElement === retryBtnRef.current && !next.unavailable) {
          pendingRecoveryFocusRef.current = true;
        }
        retryingRef.current = false;
        setRetrying(false);
        setUsage(next);
      })
      .catch(() => {
        if (controller.signal.aborted) return;
        retryingRef.current = false;
        setRetrying(false);
        setUsage(PLAN_USAGE_UNAVAILABLE);
      });
  }, [usageTextOverride, loadLimits, now]);

  useEffect(() => {
    if (!pendingRecoveryFocusRef.current || usage.unavailable || retrying) return;
    pendingRecoveryFocusRef.current = false;
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement || !active.isConnected) {
      openOrbynRef.current?.focus();
    }
  }, [usage.unavailable, retrying]);

  useEffect(() => {
    refreshLimits();
    const onFocus = () => refreshLimits();
    window.addEventListener("focus", onFocus);
    let active = true;
    let stopOpened: (() => void) | undefined;
    if (launcherClient) {
      void launcherClient
        .on("menubar://opened", () => refreshLimits())
        .then((stop) => {
          if (active) stopOpened = stop;
          else stop();
        })
        .catch(() => undefined);
    }
    return () => {
      active = false;
      retryingRef.current = false;
      window.removeEventListener("focus", onFocus);
      stopOpened?.();
      limitsAbortRef.current?.abort();
    };
  }, [refreshLimits, launcherClient]);

  const platform: LauncherPlatform =
    platformOverride
    ?? launcherState?.platform
    ?? (/mac/i.test(navigator.platform || navigator.userAgent) ? "macos" : "windows");

  const shortcutRegistered = registeredOverride ?? launcherState?.shortcut_registered ?? false;
  const shortcut = quickLauncherShortcutText(launcherState?.shortcut ?? DEFAULT_QUICK_LAUNCHER_SHORTCUT, platform);
  const groups = buildPopoverGroups({
    threads: Object.values(threadsMap),
    projects,
    approvals,
    terminalWaitingIds,
    now,
  });

  const mod = platform === "macos" ? "⌘" : "Ctrl+";
  const noneActive = groups.needsYou.length === 0 && groups.running.length === 0;
  const pillTone: StatusPillTone =
    groups.needsYou.length > 0 ? "waiting" : groups.running.length > 0 ? "working" : "idle";

  const focusThread = (threadId: string) => {
    if (onFocusThread) onFocusThread(threadId);
    else void runAction({ type: "focus_thread", thread_id: threadId });
  };

  const openOrbyn = () => {
    if (onOpenOrbyn) onOpenOrbyn();
    else void runAction({ type: "open_orbyn" });
  };

  const openQuickLauncher = () => {
    if (onOpenQuickLauncher) onOpenQuickLauncher();
    else void runAction({ type: "open_quick_launcher" });
  };

  const openSettings = () => {
    if (onOpenSettings) onOpenSettings();
    else void runAction({ type: "open_settings_quick_launcher" });
  };

  const newThread = () => {
    if (onNewThread) onNewThread();
    else void runAction({ type: "new_thread", project_id: draftProject, draft: null });
  };

  const quit = () => {
    if (onQuit) onQuit();
    else void runAction({ type: "quit" });
  };

  return (
    <div className="menubar-popover" role="dialog" aria-label="Orbyn menu">
      <div className="menubar-head">
        <span className="menubar-brand">
          <Logo size={16} />
          <span>Orbyn Engineering</span>
        </span>
        <StatusPill tone={pillTone} label={groups.subtitle} />
      </div>

      <div className="menubar-scroll">
        {noneActive ? (
          <div className="menubar-empty">No chats need attention.</div>
        ) : null}

        <MenubarThreadSection label="Needs you" items={groups.needsYou} onSelect={focusThread} />
        <MenubarThreadSection label="Running" items={groups.running} onSelect={focusThread} />
        <MenubarThreadSection label="Finished" items={groups.finished} onSelect={focusThread} />
      </div>

      <div className="menubar-usage">
        <div className="menubar-usage-head">
          <span className="menubar-usage-title">Plan usage</span>
          {usage.plan ? <StatusPill tone="idle" label={usage.plan} /> : null}
        </div>
        {usage.usedPercent !== null ? (
          <UsageMeter
            value={usage.usedPercent}
            valueLabel={usage.text}
            sublabel={usage.resetsLabel ?? undefined}
            ariaLabel="Plan usage"
          />
        ) : (
          <div className="menubar-usage-sub" role="status" aria-live="polite">
            <span className="menubar-usage-text">{retrying ? CHECKING_USAGE.text : usage.text}</span>
            {usage.unavailable || retrying ? (
              <button
                ref={retryBtnRef}
                type="button"
                className="menubar-usage-retry"
                aria-disabled={retrying || undefined}
                aria-busy={retrying || undefined}
                onClick={() => { if (!retrying) refreshLimits(true); }}
              >
                {retrying ? "Retrying…" : "Retry"}
              </button>
            ) : usage.resetsLabel ? (
              <span className="menubar-usage-reset">{usage.resetsLabel}</span>
            ) : null}
          </div>
        )}
      </div>

      <div className="menubar-menu">
        <button ref={openOrbynRef} type="button" className="menubar-action" onClick={openOrbyn}>
          <span>Open Orbyn</span>
          <span className="menubar-shortcut">{mod}O</span>
        </button>

        <button type="button" className="menubar-action" onClick={newThread}>
          <span>New chat</span>
          <span className="menubar-shortcut">{mod}N</span>
        </button>

        {platform === "macos" ? (
          <button type="button" className="menubar-action" onClick={() => void runAction({ type: "point_and_chat" })}>
            <span>Point and Chat</span>
          </button>
        ) : null}

        <button type="button" className="menubar-action" onClick={openQuickLauncher}>
          <span>Search chats</span>
          <span className="menubar-shortcut">{shortcutRegistered ? shortcut : "no shortcut"}</span>
        </button>

        <button type="button" className="menubar-action" onClick={openSettings}>
          <span>Settings…</span>
          <span className="menubar-shortcut">{mod},</span>
        </button>

        <div className="menubar-divider" />

        <button type="button" className="menubar-action menubar-action-quit" onClick={quit}>
          <span>Quit Orbyn</span>
          <span className="menubar-shortcut">{mod}Q</span>
        </button>
      </div>
    </div>
  );
}
