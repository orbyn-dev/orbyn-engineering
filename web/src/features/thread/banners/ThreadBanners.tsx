import "./ThreadBanners.css";
import { useNow } from "../../../lib/useNow";
import { CircleAlert, Clock, Gauge, Loader2, Minimize2, RotateCcw, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import type { EngineStatus, Thread, UpdateThread } from "../../../api/types";
import { usageLimitCopy, waitLeft } from "../../../lib/format";
import { topics } from "../../../lib/dataRefresh";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, IconButton } from "../../../ui/controls";
import { usageShare } from "../composer/view/ComposerExtras";
import { useCompacting } from "../useCompacting";
import { failureIsRefusal, failureWantsResend, isCrewWakePrompt } from "../prompts/runFailures";
import { isBareCompactPrompt } from "../../../product/timeline/compaction";
import type { MessageItem, NoticeItem, ThreadItem } from "../../../product/timeline/types";
import { isHistoricalRecord } from "../crew/AskChief";
import { useComposerCrew } from "../crew/useComposerCrew";
import { findThreadFallback, useHideFocusRestore } from "../focus/focusRestore";

const dismissed = new Set<string>();
const activeFailureKeys = new Map<string, number>();
const bannerListeners = new Set<() => void>();

function notifyBannerListeners(): void {
  for (const listener of bannerListeners) listener();
}

export function subscribeErrorBannerState(listener: () => void): () => void {
  bannerListeners.add(listener);
  return () => {
    bannerListeners.delete(listener);
  };
}

const bannerKey = (threadId: string, key: string): string => `${threadId}:${key}`;

export function isErrorBannerMounted(threadId: string | null, key: string): boolean {
  if (!threadId) return false;
  const scopedKey = bannerKey(threadId, key);
  return (activeFailureKeys.get(scopedKey) ?? 0) > 0 && !dismissed.has(scopedKey);
}

export const BUNDLED_DEEPSEEK_AUTH_MESSAGE =
  "Check your API key in DeepSeek → Connections, then retry.";

export function isBundledEngineId(engineId: string | null | undefined): boolean {
  return Boolean(engineId && (engineId === "deepseek" || engineId.startsWith("deepseek:")));
}

export function failedEngineOf(failure: NoticeItem, threadEngine?: string | null): string | null {
  return failure.signIn?.engine ?? failure.runEngine ?? threadEngine ?? null;
}

const KNOWN_ENGINE_NAMES: Record<string, string> = {
  claude: "Claude Code",
  codex: "Codex",
  opencode: "OpenCode",
  gemini: "Gemini",
  cursor: "Cursor",
  pi: "Pi",
  muse: "Muse",
  kiro: "Kiro",
  "orbyn-harness": "Orbyn Harness",
};

export function displayEngineName(engineId: string | null | undefined, engines?: readonly EngineStatus[] | null): string | null {
  if (!engineId) return null;
  const found = engines?.find((entry) => entry.id === engineId)?.name;
  if (found) return found;
  if (isBundledEngineId(engineId)) return "DeepSeek";
  return KNOWN_ENGINE_NAMES[engineId] ?? engineId;
}

export function isBundledSignInFailure(failure: NoticeItem, failedEngineId: string | null): boolean {
  if (failure.signIn) {
    return isBundledEngineId(failedEngineId);
  }
  if (!isBundledEngineId(failedEngineId)) return false;
  return /isn['’]t connected\. open connection settings|not logged in|not signed in|authentication required|invalid api key|no api key|missing api key|missing_credential|unauthorized|401/i.test(failure.text);
}

export function formatFailureCopy(
  failure: NoticeItem,
  threadEngine: string | null | undefined,
  engines?: readonly EngineStatus[] | null,
) {
  const failedEngineId = failedEngineOf(failure, threadEngine);
  const bundledSignIn = isBundledSignInFailure(failure, failedEngineId);
  const failedEngineLabel = displayEngineName(failedEngineId, engines);
  const switchedEngine = Boolean(failedEngineId && threadEngine && failedEngineId !== threadEngine);
  let baseText = usageLimitCopy(failure.text) ?? failure.text;
  if (bundledSignIn && /^(?:DeepSeek isn['’]t connected\. Open connection settings|This engine is not signed in\.)/.test(baseText)) {
    baseText = BUNDLED_DEEPSEEK_AUTH_MESSAGE;
  }
  if (failure.signIn && !bundledSignIn && failure.signIn.command && !baseText.includes(failure.signIn.command)) {
    baseText = `${baseText} Run \`${failure.signIn.command}\`, then try again.`;
  }
  const text = switchedEngine && failedEngineLabel ? `${failedEngineLabel} failed: ${baseText}` : baseText;
  return { text, failedEngineId, failedEngineLabel, switchedEngine, bundledSignIn };
}

const CONTINUE = "Continue where you left off.";

const resetLabel = (at: string) =>
  new Date(at).toLocaleString(undefined, { weekday: "short", hour: "numeric", minute: "2-digit" });

/** An engine stopped on a limit: its words, when it comes back, and what to do until then. */
export function LimitBanner({ thread }: { thread: Thread }) {
  const refreshThread = useWorkspace((state) => state.refreshThread);
  const putThread = useWorkspace((state) => state.putThread);
  const pushToast = useUi((state) => state.pushToast);
  const limit = thread.lifecycle?.limit;
  // One write at a time: a second press while one is in flight sends nothing. The buttons are marked, not disabled, so focus stays on the one pressed.
  const pending = useRef(false);
  const [busy, setBusy] = useState(false);
  const bannerRef = useRef<HTMLDivElement>(null);
  const resetsAt = limit?.resets_at ? Date.parse(limit.resets_at) : Number.NaN;
  // The clock ticks only while a wait is still ahead, and stops once it is over.
  const now = useNow(!Number.isNaN(resetsAt) && Date.now() < resetsAt + 1000);
  const hidden = !limit || Boolean(thread.active_run) || isHistoricalRecord(thread);
  const focusRestore = useHideFocusRestore(hidden, thread.id);
  if (hidden) return null;
  const failed = (error: unknown) => { focusRestore.clear(); pushToast(`Couldn't do that. ${toFailure(error).message}`); };
  const once = (write: () => Promise<unknown>) => {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    void write().finally(() => { pending.current = false; setBusy(false); });
  };
  const patch = (body: UpdateThread) => once(() => api.patchThread(thread.id, body).then(putThread, failed));
  const held = busy || undefined;
  const future = !Number.isNaN(resetsAt) && resetsAt > now;
  const over = !Number.isNaN(resetsAt) && !future;
  const snoozedUntilReset = future && thread.lifecycle?.snoozed_until != null &&
    Date.parse(thread.lifecycle.snoozed_until) === resetsAt;
  const minutes = Math.ceil((resetsAt - now) / 60_000);
  return (
    <div ref={bannerRef} className="thread-error thread-limit" data-waiting={future || undefined} role="group" aria-label="Limited">
      <div className="limit-head">
        <Gauge size={14} aria-hidden />
        {/* Only text that does not change each second is announced; the countdown itself is not. */}
        <span className="thread-limit-status" role="status">
          {usageLimitCopy(limit.message) ?? <><span className="limit-label">Rate limited</span> {limit.message}</>}
          {limit.resets_at ? ` Resets ${resetLabel(limit.resets_at)}.` : ""}
          {over ? " The wait is over." : ""}
          {future ? <span className="sr-only">{` Try again in about ${minutes === 1 ? "a minute" : `${minutes} minutes`}.`}</span> : null}
        </span>
      </div>
      <div className="limit-row">
        {future ? <LimitCountdown limit={limit} now={now} /> : null}
        <div className="limit-actions">
          <Button
            small
            tone="quiet"
            icon={<RotateCcw size={12} aria-hidden />}
            aria-disabled={held}
            onClick={() => once(() => {
              focusRestore.arm(bannerRef.current);
              return api.startRun(thread.id, CONTINUE).then(() => refreshThread(thread.id), failed);
            })}
          >
            Resume
          </Button>
          {future ? (
            <Button small tone="quiet" aria-disabled={held} onClick={() => patch({ resume_at_reset: limit.resume_at === null })}>
              {limit.resume_at ? "Cancel auto-resume" : "Resume at reset"}
            </Button>
          ) : null}
          {future ? (
            <Button
              small
              tone="quiet"
              icon={<Clock size={12} aria-hidden />}
              aria-disabled={held}
              onClick={() => patch(snoozedUntilReset ? { wake: true } : { snoozed_until: limit.resets_at ?? undefined })}
            >
              {snoozedUntilReset ? "Wake now" : "Snooze until reset"}
            </Button>
          ) : null}
        </div>
      </div>
    </div>
  );
}

/** Above this share of the context window, the thread is "nearly full" and the banner offers to compact. */
export const CONTEXT_FULL_PERCENT = 90;

/** Whether the thread's context window is at or above the compact-offer threshold while idle. */
export function isContextNearlyFull(usage: Parameters<typeof usageShare>[0], active: boolean): boolean {
  if (active) return false;
  const share = usageShare(usage);
  return share !== null && Math.min((share.used / share.window) * 100, 100) >= CONTEXT_FULL_PERCENT;
}

/**
 * When the context window is nearly full, the banner says how full and offers
 * Compact now. It reuses the composer's context-percent source and the same
 * `/compact` command the context meter runs, so it only appears for a thread
 * whose engine lists that command and is not mid-run.
 */
export function ContextFullBanner({ thread }: { thread: Thread }) {
  const usage = useThreadLogs((state) => state.logs[thread.id]?.usage);
  const compacting = useCompacting(thread);
  const commands = useAsync(`context-full-commands:${thread.id}`, (signal) => api.commands(thread.id, signal), {
    refreshOn: topics("models", `models:${thread.engine}`),
  });
  const [error, setError] = useState<string | null>(null);
  const [dismissed, setDismissed] = useState(false);
  // One compact at a time: a second press before active_run catches up sends nothing, so a rejected resend can't overwrite the banner while the first run is in flight.
  const activeThreadId = useRef(thread.id);
  activeThreadId.current = thread.id;
  const pending = useRef(false);
  const [busy, setBusy] = useState(false);
  const bannerRef = useRef<HTMLDivElement>(null);
  const share = usageShare(usage);
  const percent = share ? Math.min((share.used / share.window) * 100, 100) : 0;
  const nearlyFull = share !== null && percent >= CONTEXT_FULL_PERCENT;
  const inProgress = busy || compacting;
  const progressFocus = useHideFocusRestore(inProgress, thread.id);
  const dismissFocus = useHideFocusRestore(dismissed, thread.id);

  useEffect(() => {
    activeThreadId.current = thread.id;
    pending.current = false;
    setBusy(false);
    setError(null);
    setDismissed(false);
  }, [thread.id]);

  useEffect(() => {
    if (!nearlyFull && !inProgress) {
      setError(null);
      setDismissed(false);
    } else if (thread.active_run !== null && !inProgress) {
      setError(null);
    }
  }, [nearlyFull, inProgress, thread.active_run]);

  if (dismissed) return null;
  if (!inProgress && (thread.active_run !== null || (!error && !nearlyFull))) return null;
  if (!commands.data?.some((command) => command.name === "compact")) return null;

  const compact = () => {
    if (pending.current) return;
    const targetThreadId = thread.id;
    progressFocus.arm(bannerRef.current);
    pending.current = true;
    setBusy(true);
    setError(null);
    api.startRun(targetThreadId, "/compact").then(
      (run) => {
        if (run?.id) useThreadLogs.getState().addPrompt(targetThreadId, { runId: run.id, text: "/compact" });
        void useWorkspace.getState().refreshThread(targetThreadId);
      },
      (failure: unknown) => {
        if (activeThreadId.current === targetThreadId) {
          setError(`Couldn't compact. ${toFailure(failure).message}`);
        }
      },
    ).finally(() => {
      if (activeThreadId.current === targetThreadId) {
        pending.current = false;
        setBusy(false);
      }
    });
  };

  const label = inProgress
    ? "Compacting conversation…"
    : error ?? `Context ${Math.round(percent)}% full.`;

  return (
    <div
      ref={bannerRef}
      className="thread-error thread-context-full"
      role={error && !inProgress ? "alert" : "status"}
      data-error={error && !inProgress ? "" : undefined}
    >
      {inProgress ? (
        <Loader2 size={14} className="spin" aria-hidden />
      ) : error ? (
        <CircleAlert size={14} aria-hidden />
      ) : (
        <Minimize2 size={14} aria-hidden />
      )}
      <span className="thread-context-full-text">{label}</span>
      {!inProgress ? (
        <div className="thread-context-full-actions">
          <Button small tone="quiet" onClick={compact}>
            {error ? "Try again" : "Compact now"}
          </Button>
          {error ? (
            <IconButton
              label="Dismiss"
              onClick={() => {
                dismissFocus.arm(bannerRef.current);
                setDismissed(true);
                setError(null);
              }}
            >
              <X size={14} aria-hidden />
            </IconButton>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

function isRetryableUserPrompt(item: ThreadItem): item is MessageItem {
  return (
    item.kind === "message" &&
    item.role === "user" &&
    !isCrewWakePrompt(item.text) &&
    !isBareCompactPrompt(item.text, item.attachments?.length ?? 0)
  );
}

/** The latest failure, with a way to send the same prompt again. Dismissal lasts the session. */
export function ThreadErrorBanner({ thread }: { thread: Thread }) {
  const items = useThreadLogs((state) => state.logs[thread.id]?.items);
  const [, redraw] = useState(0);
  const [retrying, setRetrying] = useState(false);
  const pending = useRef(false);
  const bannerRef = useRef<HTMLDivElement>(null);
  const refreshThread = useWorkspace((state) => state.refreshThread);
  const pushToast = useUi((state) => state.pushToast);
  const engines = useWorkspace((state) => state.engines.data);
  const crew = useComposerCrew(thread, (thread.lifecycle?.relation === "side" || thread.lifecycle?.relation === "side_chat"), thread.active_run != null, (m) => { if (m) pushToast(m); });
  const canShow = !thread.active_run && thread.last_run_state === "failed" && !thread.lifecycle?.limit && Boolean(items);
  const failure = canShow ? items?.findLast((item): item is NoticeItem => item.kind === "notice" && item.tone === "error") : undefined;
  const failedEngineId = failure ? failedEngineOf(failure, thread.engine) : null;
  const failedEngine = failedEngineId ? engines?.find((entry) => entry.id === failedEngineId) : undefined;
  const sessionBusy = Boolean(failure) && !isHistoricalRecord(thread) && (failedEngineId === "codex" || failedEngine?.instance_of === "codex")
    && failure?.code === "engine_failed" && (failure.text.startsWith("Codex session busy: ")
      || /^thread [0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12} already has an active writer$/i.test(failure.text));
  const scopedFailureKey = failure ? bannerKey(thread.id, failure.key) : null;
  const busyDismissKey = sessionBusy && failure?.runId ? `${thread.id}:${failure.runId}` : null;
  const preparationOwned = failure?.code === "workspace_preparation_failed" || failure?.code === "workspace_preparation_unavailable";
  const bannerHidden = !failure || (sessionBusy ? Boolean(busyDismissKey && dismissed.has(busyDismissKey))
    : Boolean(scopedFailureKey && dismissed.has(scopedFailureKey)) || preparationOwned);
  const activeKey = bannerHidden ? null : scopedFailureKey;

  useEffect(() => {
    if (!activeKey) return;
    activeFailureKeys.set(activeKey, (activeFailureKeys.get(activeKey) ?? 0) + 1);
    notifyBannerListeners();
    return () => {
      const count = (activeFailureKeys.get(activeKey) ?? 1) - 1;
      if (count <= 0) activeFailureKeys.delete(activeKey);
      else activeFailureKeys.set(activeKey, count);
      notifyBannerListeners();
    };
  }, [activeKey]);

  const focusRestore = useHideFocusRestore(bannerHidden, thread.id);
  if (!failure || bannerHidden) return null;
  if (sessionBusy && busyDismissKey && failure.runId) {
    return (
      <SessionBusyBanner key={busyDismissKey} threadId={thread.id} runId={failure.runId} dismissKey={busyDismissKey}
        onDismiss={(fallback) => { if (fallback !== undefined) focusRestore.armWith(fallback); redraw((c) => c + 1); }} />
    );
  }
  if (sessionBusy) {
    return (
      <div className="thread-error" role="alert">
        <CircleAlert size={14} aria-hidden />
        <span>This Codex session is in use. The failed run could not be identified for recovery.</span>
      </div>
    );
  }
  const prompt = items?.findLast(isRetryableUserPrompt);
  const copy = formatFailureCopy(failure, thread.engine, engines);
  // A no-reply, lost-conversation, or network failure uses Resend (preserving attachments);
  // a policy/content-filter refusal drops blind Retry so it never loops the same prompt.
  const resend = failureWantsResend(failure.text);
  const refusal = failureIsRefusal(failure.text, failure.code);
  const retry = () => {
    if (pending.current || prompt?.kind !== "message") return;
    const text = prompt.text;
    const attachmentIds = prompt.attachments?.map((attachment) => attachment.id) ?? [];
    const startDirect = () =>
      (attachmentIds.length > 0 ? api.startRun(thread.id, text, attachmentIds) : api.startRun(thread.id, text)).then(
        () => void refreshThread(thread.id),
        (error: unknown) => { focusRestore.clear(); pushToast(`Couldn't retry. ${toFailure(error).message}`); },
      );
    focusRestore.arm(bannerRef.current);
    pending.current = true;
    setRetrying(true);
    if (!crew.crewEnabled) {
      void startDirect().finally(() => { pending.current = false; setRetrying(false); });
      return;
    }
    void crew.routeChannelPost(text.trim()).then((outcome) => {
      if (outcome === "blocked") { focusRestore.clear(); return undefined; }
      return startDirect();
    }).finally(() => { pending.current = false; setRetrying(false); });
  };
  const harnessEngine = engines?.find((entry) => entry.id === "orbyn-harness");
  const disabledHarness = thread.engine === "orbyn-harness" && engines !== null && (!harnessEngine || !harnessEngine.installed);
  const showProviderSettings = copy.bundledSignIn || (failure.signIn && !failure.signIn.command) || disabledHarness;
  return (
    <div ref={bannerRef} className="thread-error" role="alert">
      <CircleAlert size={14} aria-hidden />
      <span>{copy.text}</span>
      <div className="thread-error-actions">
        {showProviderSettings ? <Button small tone="primary" onClick={() => navigate({ name: "settings", section: disabledHarness ? "harness" : "providers" })}>Open provider settings</Button> : null}
        {!isHistoricalRecord(thread) && !disabledHarness && prompt && resend ? <ResendButton threadId={thread.id} seq={failure.seq} label="Resend" /> : null}
        {!isHistoricalRecord(thread) && !disabledHarness && prompt && !resend && !refusal ? (
          <Button small tone="quiet" disabled={retrying} icon={<RotateCcw size={12} aria-hidden />} onClick={retry}>Retry</Button>
        ) : null}
        <IconButton label="Dismiss error" onClick={() => { focusRestore.arm(bannerRef.current); if (scopedFailureKey) dismissed.add(scopedFailureKey); notifyBannerListeners(); redraw((c) => c + 1); }}>
          <X size={14} aria-hidden />
        </IconButton>
      </div>
    </div>
  );
}

function SessionBusyBanner({ threadId, runId, dismissKey, onDismiss }: {
  threadId: string;
  runId: string;
  dismissKey: string;
  onDismiss(fallback?: HTMLElement | null): void;
}) {
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const bannerRef = useRef<HTMLDivElement>(null);
  const recover = (fresh: boolean) => {
    if (pending.current) return;
    const fallback = bannerRef.current?.contains(document.activeElement) ? findThreadFallback(bannerRef.current) : undefined;
    pending.current = true;
    setBusy(true);
    void api.recoverSession(threadId, runId, fresh).then(
      () => {
        dismissed.add(dismissKey);
        notifyBannerListeners();
        onDismiss(fallback);
        void useWorkspace.getState().refreshThread(threadId);
      },
      (error: unknown) => useUi.getState().pushToast(`Couldn't recover. ${toFailure(error).message}`),
    ).finally(() => {
      pending.current = false;
      setBusy(false);
    });
  };
  return (
    <div ref={bannerRef} className="thread-error" role="alert">
      <CircleAlert size={14} aria-hidden />
      <span>This conversation is being used by another Codex session. Your message and completed Crew results have been preserved.</span>
      <Button small tone="quiet" disabled={busy} onClick={() => recover(false)}>Retry connection</Button>
      <Button small tone="quiet" disabled={busy} onClick={() => recover(true)}>Continue in new session</Button>
      <Button small tone="quiet" disabled={busy} onClick={() => {
        const fallback = bannerRef.current?.contains(document.activeElement) ? findThreadFallback(bannerRef.current) : undefined;
        dismissed.add(dismissKey);
        notifyBannerListeners();
        onDismiss(fallback);
      }}>Cancel</Button>
    </div>
  );
}

/** Sends the person's last message before the failure again, as a new run. Disabled while it sends. */
export function ResendButton({ threadId, seq, label = "Resend" }: { threadId: string; seq: number; label?: string }) {
  const items = useThreadLogs((state) => state.logs[threadId]?.items);
  const thread = useWorkspace((state) => state.threads[threadId]);
  const refreshThread = useWorkspace((state) => state.refreshThread);
  const pushToast = useUi((state) => state.pushToast);
  const [sending, setSending] = useState(false);
  const pending = useRef(false);
  const crew = useComposerCrew(
    thread ?? ({ id: threadId, project_id: "" } as Thread),
    !thread || (thread.lifecycle?.relation === "side" || thread.lifecycle?.relation === "side_chat"),
    thread?.active_run != null,
    (message) => {
      if (message) pushToast(message);
    },
  );
  const prompt = items?.findLast((item) => item.seq < seq && isRetryableUserPrompt(item));
  if (isHistoricalRecord(thread) || !prompt || prompt.kind !== "message") return null;
  const send = () => {
    if (pending.current) return;
    const text = prompt.text;
    const attachmentIds = prompt.attachments?.map((attachment) => attachment.id) ?? [];
    const startDirect = () =>
      (attachmentIds.length > 0
        ? api.startRun(threadId, text, attachmentIds)
        : api.startRun(threadId, text)
      ).then(
        () => void refreshThread(threadId),
        (error: unknown) => pushToast(`Couldn't resend. ${toFailure(error).message}`),
      );
    pending.current = true;
    setSending(true);
    if (!crew.crewEnabled) {
      void startDirect().finally(() => {
        pending.current = false;
        setSending(false);
      });
      return;
    }
    void crew
      .routeChannelPost(text.trim())
      .then((outcome) => {
        if (outcome === "blocked") return;
        return startDirect();
      })
      .finally(() => {
        pending.current = false;
        setSending(false);
      });
  };
  return (
    <Button
      small
      tone="quiet"
      disabled={sending || thread?.active_run != null}
      icon={<RotateCcw size={12} aria-hidden />}
      onClick={send}
    >
      {label}
    </Button>
  );
}

/** A preparation failure keeps its recovery action with the failed run. */
export function PreparationRetryButton({ threadId, runId }: { threadId: string; runId: string }) {
  const thread = useWorkspace((state) => state.threads[threadId]);
  const refreshThread = useWorkspace((state) => state.refreshThread);
  const pushToast = useUi((state) => state.pushToast);
  const [retrying, setRetrying] = useState(false);
  const pending = useRef(false);
  const btnRef = useRef<HTMLButtonElement>(null);
  const candidate = useAsync(
    `preparation:${threadId}:${thread?.active_run?.id ?? "idle"}:${thread?.last_run_state}:${thread?.updated_at}`,
    (signal) => api.preparationRetry(threadId, signal),
  );
  const hidden = Boolean(thread?.active_run) || candidate.data?.run_id !== runId;
  const focusRestore = useHideFocusRestore(hidden, threadId);
  if (hidden) return null;
  const retry = () => {
    if (pending.current) return;
    focusRestore.arm(btnRef.current);
    pending.current = true;
    setRetrying(true);
    api.retryPreparation(threadId, runId).then(
      () => refreshThread(threadId),
      (error: unknown) => { focusRestore.clear(); pushToast(`Couldn't retry. ${toFailure(error).message}`); },
    ).finally(() => {
      pending.current = false;
      setRetrying(false);
    });
  };
  return <Button ref={btnRef} small tone="quiet" disabled={retrying} icon={<RotateCcw size={12} aria-hidden />} onClick={retry}>Retry</Button>;
}

/** "Try again in 2m 14s", counting down, with a bar for how much of the wait has passed. Not a live region. */
function LimitCountdown({ limit, now }: { limit: { stopped_at: string; resets_at: string | null }; now: number }) {
  const end = limit.resets_at ? Date.parse(limit.resets_at) : Number.NaN;
  const start = Date.parse(limit.stopped_at);
  const share = Number.isNaN(start) || end <= start ? 0 : Math.min(Math.max((now - start) / (end - start), 0), 1);
  return (
    <span className="limit-wait" aria-hidden>
      Try again in <b className="limit-left">{waitLeft(end - now)}</b>.
      <span className="xbar" role="presentation">
        <i style={{ width: `${Math.round(share * 100)}%` }} />
      </span>
    </span>
  );
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** The import date from the service, drawn as the frame says: 22 Nov. */
function importedDate(at: string): string {
  const match = /^(\d{4})-(\d{2})-(\d{2})/.exec(at);
  if (!match) return new Date(at).toLocaleDateString(undefined, { day: "numeric", month: "short" });
  return `${Number(match[3])} ${MONTHS[Number(match[2]) - 1] ?? ""}`.trim();
}

/** The one line after imported history: when it came in, and that the next message starts a fresh session. */
export function ImportedThreadMarker({ thread }: { thread: Thread }) {
  if (thread.source !== "orbyn-transcript" || !thread.imported_at) return null;
  return (
    <p className="imported-marker" role="note">
      Imported {importedDate(thread.imported_at)} · fresh session
    </p>
  );
}
