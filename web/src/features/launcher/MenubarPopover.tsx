import { Check, Loader2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../api/client";
import type { LimitsOverview } from "../../api/types";
import { readLimits } from "../../lib/limitsStore";
import { useUi } from "../../product/state/ui";
import { useWaitingThreadIds } from "../../product/state/waitingThreads";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { buildPopoverGroups, formatPlanUsage } from "./model";
import { useQuickLauncher } from "./runtime";
import type { LauncherPlatform } from "./types";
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
  onNewThread?(): void;
  onQuit?(): void;
}

/**
 * Menu-bar popover (Pass 514 `menubar-popover`, `menubar-popover-empty`, `quick-launcher-shortcut-failed`).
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

  const [usageText, setUsageText] = useState<string>(usageTextOverride ?? "Checking plan usage…");
  const limitsAbortRef = useRef<AbortController | null>(null);

  const refreshLimits = useCallback(() => {
    if (usageTextOverride !== undefined) {
      setUsageText(usageTextOverride);
      return;
    }
    limitsAbortRef.current?.abort();
    const controller = new AbortController();
    limitsAbortRef.current = controller;
    const fetchLimits = loadLimits
      ? () => loadLimits(controller.signal)
      : () => readLimits("overview", (force) => api.limits(force, controller.signal), { signal: controller.signal });
    void fetchLimits()
      .then((overview) => {
        if (!controller.signal.aborted) setUsageText(formatPlanUsage(overview));
      })
      .catch(() => {
        if (!controller.signal.aborted) setUsageText("Free / local engines");
      });
  }, [usageTextOverride, loadLimits]);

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
      window.removeEventListener("focus", onFocus);
      stopOpened?.();
      limitsAbortRef.current?.abort();
    };
  }, [refreshLimits, launcherClient]);

  const platform: LauncherPlatform =
    platformOverride
    ?? launcherState?.platform
    ?? (/mac/i.test(navigator.platform || navigator.userAgent) ? "macos" : "windows");

  const shortcutRegistered = registeredOverride ?? launcherState?.shortcut_registered ?? true;
  const groups = buildPopoverGroups({
    threads: Object.values(threadsMap),
    projects,
    approvals,
    terminalWaitingIds,
    now,
  });

  const mod = platform === "macos" ? "⌘" : "Ctrl+";
  const noneActive = groups.needsYou.length === 0 && groups.running.length === 0;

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
        <span className="menubar-brand">Orbyn</span>
        <span className="menubar-subtitle">{groups.subtitle}</span>
      </div>

      <div className="menubar-scroll">
        {noneActive ? (
          <div className="menubar-empty">No thread is running or waiting for you.</div>
        ) : null}

        {groups.needsYou.length > 0 ? (
          <>
            <div className="menubar-group-label">Needs you</div>
            {groups.needsYou.map((item) => (
              <button
                key={item.thread.id}
                type="button"
                className="menubar-row"
                onClick={() => focusThread(item.thread.id)}
              >
                <span className="menubar-glyph">
                  <span className="menubar-dot" aria-label="Needs you" />
                </span>
                <span className="menubar-row-body">
                  <span className="menubar-row-title">{item.thread.title}</span>
                  <span className="menubar-row-meta">{item.projectName} · {item.stateSummary}</span>
                </span>
                <span className="menubar-row-age">{item.age}</span>
              </button>
            ))}
          </>
        ) : null}

        {groups.running.length > 0 ? (
          <>
            <div className="menubar-group-label">Running</div>
            {groups.running.map((item) => (
              <button
                key={item.thread.id}
                type="button"
                className="menubar-row"
                onClick={() => focusThread(item.thread.id)}
              >
                <span className="menubar-glyph">
                  <Loader2 size={14} className="spin" aria-label="Running" />
                </span>
                <span className="menubar-row-body">
                  <span className="menubar-row-title">{item.thread.title}</span>
                  <span className="menubar-row-meta">{item.projectName} · {item.stateSummary}</span>
                </span>
                <span className="menubar-row-age">{item.age}</span>
              </button>
            ))}
          </>
        ) : null}

        {groups.finished.length > 0 ? (
          <>
            <div className="menubar-group-label">Finished</div>
            {groups.finished.map((item) => (
              <button
                key={item.thread.id}
                type="button"
                className="menubar-row"
                onClick={() => focusThread(item.thread.id)}
              >
                <span className="menubar-glyph">
                  <Check size={14} aria-label="Finished" />
                </span>
                <span className="menubar-row-body">
                  <span className="menubar-row-title">{item.thread.title}</span>
                  <span className="menubar-row-meta">{item.projectName} · {item.stateSummary}</span>
                </span>
                <span className="menubar-row-age">{item.age}</span>
              </button>
            ))}
          </>
        ) : null}
      </div>

      <div className="menubar-group-label">Plan usage</div>
      <div className="menubar-usage">{usageText}</div>

      <div className="menubar-divider" />

      <button type="button" className="menubar-action" onClick={openOrbyn}>
        <span>Open Orbyn</span>
        <span className="menubar-shortcut">{mod}O</span>
      </button>

      {!shortcutRegistered ? (
        <button type="button" className="menubar-action" onClick={openQuickLauncher}>
          <span>Open quick launcher</span>
          <span className="menubar-shortcut">no shortcut</span>
        </button>
      ) : null}

      <button type="button" className="menubar-action" onClick={newThread}>
        <span>New thread</span>
        <span className="menubar-shortcut">{mod}N</span>
      </button>

      <button type="button" className="menubar-action" onClick={quit}>
        <span>Quit Orbyn</span>
        <span className="menubar-shortcut">{mod}Q</span>
      </button>
    </div>
  );
}
