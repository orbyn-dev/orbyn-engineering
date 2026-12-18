import { TriangleAlert, X } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { offerCompact } from "./compactOffer";
import { useCompacting } from "../../useCompacting";
import type { ThreadItem } from "../../../../product/timeline/types";
import { api, readChatHint } from "../../api";
import type { EngineLimits, EngineStatus, JsonValue, UsageSessionRow } from "../../../../api/types";
import { relativeTime } from "../../../../lib/format";
import { topics } from "../../../../lib/dataRefresh";
import { toFailure, useAsync } from "../../../../lib/useAsync";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useWorkspace } from "../../../../product/state/workspace";
import { Button, IconButton } from "../../../../ui/controls";
import { usePopover } from "../../../../ui/usePopover";
import { limitsKey, limitsRefreshOn, readLimits } from "../../../../lib/limitsStore";
import { useLimitsChecked } from "../../../../lib/limitsChecked";
import { LimitsAge, LimitsFailure, LimitsRefresh } from "../../../../product/ui/LimitsChecked";
import type { StashedPrompt } from "../../../../product/state/ui";
import { openUsageSession } from "../../../usage";

export const usageShare = (usage: JsonValue | null | undefined): { used: number; window: number } | null => {
  if (!usage || typeof usage !== "object" || Array.isArray(usage)) return null;
  const used = usage.total_tokens;
  const window = usage.context_window;
  return typeof used === "number" && typeof window === "number" && window > 0 ? { used, window } : null;
};

/** The engine a thread runs on, which names the topics its limits and commands change under. */
const engineOf = (threadId: string) => useWorkspace.getState().threads[threadId]?.engine ?? "";

function hasCompact(threadId: string, signal: AbortSignal, fresh: boolean) {
  const thread = useWorkspace.getState().threads[threadId];
  return readChatHint(JSON.stringify(["compact", thread?.project_id, threadId, thread?.engine, thread?.model]),
    async () => (await api.commands(threadId, signal)).some((command) => command.name === "compact"),
    (offered) => !offered, () => false, signal, fresh);
}

const count = (value: number) => Math.round(value).toLocaleString("en-US");

const compactCount = (value: number) => (value >= 1000 ? `${Math.round(value / 100) / 10}k` : String(value));

const cacheHitText = (share: number): string => {
  const percent = share * 100;
  return Number.isInteger(percent) ? `${percent}%` : `${Number(percent.toFixed(2))}%`;
};

const isFiniteNumber = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value);

function sessionUsageText(row: UsageSessionRow | null, loading: boolean): string {
  if (!row) return loading ? "Reading session usage…" : "Not recorded yet";
  if (row.unknown) return "Unknown — provider reported no usage";
  if (row.measured_zero) return "0 tokens · not started";
  const parts: string[] = [
    isFiniteNumber(row.cumulative_tokens) ? `${count(row.cumulative_tokens)} tokens` : "Unknown tokens",
  ];
  if (isFiniteNumber(row.cache_hit)) parts.push(`${cacheHitText(row.cache_hit)} cache hit`);
  if (isFiniteNumber(row.speed_tokens_per_second)) parts.push(`~${Math.round(row.speed_tokens_per_second)} tok/s`);
  if (isFiniteNumber(row.turns)) parts.push(`${row.turns} turn${row.turns === 1 ? "" : "s"}`);
  if (isFiniteNumber(row.steps)) parts.push(`${row.steps} step${row.steps === 1 ? "" : "s"}`);
  return parts.join(" · ");
}

function sessionUsageNote(row: UsageSessionRow | null, loading: boolean): string | null {
  if (!row) return loading ? null : "No request-level usage is recorded for this session yet.";
  if (row.unknown) return "The provider reported no usage; Unknown is not zero.";
  if (row.measured_zero) return "No call has run in this session yet: a measured zero.";
  return "Cumulative across every model call in this session, including cache reads and output.";
}

/** How full the context window is, as the engine last reported it. */
/** The ring alone reads as a spinner when little is used, so the number sits beside it. */
export const percentLabel = (value: number) =>
  value < 10 ? `${value.toFixed(1).replace(/\.0$/, "")}%` : `${Math.round(value)}%`;

export function ContextMeter({ threadId, disabled }: { threadId: string; disabled: boolean }) {
  const usage = useThreadLogs((state) => state.logs[threadId]?.usage);
  const thread = useWorkspace((state) => state.threads[threadId]);
  const compacting = useCompacting(thread);
  const share = usageShare(usage);
  const commands = useAsync(
    `meter-commands:${threadId}`,
    (signal, context) => hasCompact(threadId, signal, context.force || context.background),
    {
      enabled: share !== null,
      refreshOn: topics("models", `models:${engineOf(threadId)}`),
    },
  );
  const session = useAsync(
    `usage-session:${threadId}:${share ? `${share.used}:${share.window}` : "none"}`,
    (signal) => api.usageSessions(undefined, threadId, signal),
    { enabled: share !== null },
  );
  const activeThreadId = useRef(threadId);
  activeThreadId.current = threadId;
  const pending = useRef(false);
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const popId = useId();
  const wrapRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    activeThreadId.current = threadId;
    pending.current = false;
    setOpen(false);
    setBusy(false);
    setError(null);
  }, [threadId]);
  const close = () => setOpen(false);
  usePopover({
    kind: "fields",
    root: popRef,
    trigger: () => triggerRef.current,
    active: open,
    onClose: close,
  });
  useLayoutEffect(() => {
    const pop = popRef.current;
    if (!open || !pop) return;
    const clamp = () => {
      pop.style.transform = "";
      const rect = pop.getBoundingClientRect();
      if (rect.width === 0) return;
      const margin = 12;
      const vw = window.innerWidth;
      let shift = 0;
      if (rect.left < margin) shift = margin - rect.left;
      else if (rect.right > vw - margin) shift = vw - margin - rect.right;
      if (shift !== 0) pop.style.transform = `translateX(${Math.round(shift)}px)`;
    };
    clamp();
    window.addEventListener("resize", clamp);
    return () => window.removeEventListener("resize", clamp);
  }, [open]);
  if (!share) return null;
  const percent = Math.min((share.used / share.window) * 100, 100);
  const shown = percentLabel(percent);
  const label = `Context ${shown} used, ${compactCount(share.used)} of ${compactCount(share.window)} tokens`;
  const inProgress = busy || compacting;
  const compact = () => {
    if (pending.current || disabled || inProgress) return;
    const targetThreadId = threadId;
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
  // A wrong-shaped answer stays an honest empty reading rather than throwing in the popover.
  const sessions = session.data && Array.isArray(session.data.sessions) ? session.data.sessions : [];
  const row = sessions.find((entry) => entry && typeof entry === "object" && typeof entry.thread_id === "string") ?? null;
  const sessionLoading = session.status === "loading";
  const sessionText = sessionUsageText(row, sessionLoading);
  const sessionNote = sessionUsageNote(row, sessionLoading);
  return (
    <div
      ref={wrapRef}
      className="context-meter-wrap"
      onBlur={(event) => {
        if (event.relatedTarget instanceof Node && !wrapRef.current?.contains(event.relatedTarget)) {
          close();
        }
      }}
    >
      <button
        ref={triggerRef}
        type="button"
        className="context-meter"
        data-context-trigger=""
        aria-expanded={open}
        aria-controls={popId}
        aria-label={label}
        title={label}
        onClick={() => setOpen((was) => !was)}
      >
        <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden>
          <circle cx="12" cy="12" r="9.75" pathLength="100" />
          <circle cx="12" cy="12" r="9.75" pathLength="100" strokeDasharray={`${percent} 100`} />
        </svg>
        <span aria-hidden>{shown}</span>
      </button>
      {open ? (
        <div
          ref={popRef}
          id={popId}
          className="context-pop"
          role="dialog"
          aria-label="Context and session usage"
        >
          <section className="context-pop-section">
            <div className="context-pop-head">
              <strong>Context window</strong>
              <strong className="context-pop-value">{shown}</strong>
            </div>
            <div className="context-pop-metric">
              {count(share.used)} / {count(share.window)} tokens
            </div>
            <p className="context-pop-note">
              Current prompt and conversation, not cumulative spend
            </p>
            {commands.data ? (
              <div className="context-pop-compact">
                <Button
                  small
                  tone="secondary"
                  busy={inProgress}
                  disabled={disabled || inProgress}
                  onClick={compact}
                >
                  {inProgress ? "Compacting…" : "Compact conversation"}
                </Button>
                {error ? <p className="context-pop-error" role="alert">{error}</p> : null}
              </div>
            ) : null}
          </section>
          <section className="context-pop-section">
            <div className="context-pop-head">
              <strong>Session usage</strong>
            </div>
            <div className="context-pop-metric">
              {sessionText}
            </div>
            {sessionNote ? <p className="context-pop-note">{sessionNote}</p> : null}
          </section>
          <div className="context-pop-foot">
            <Button
              small
              tone="quiet"
              onClick={() => {
                close();
                openUsageSession();
              }}
            >
              Open Usage
            </Button>
          </div>
        </div>
      ) : null}
    </div>
  );
}

/**
 * Offered when someone comes back to a Claude thread after its prompt cache
 * expired: compacting first makes the next turn cheaper. It waits for the
 * compact command to be available and goes away for this visit when dismissed.
 */
export function CompactOffer({
  threadId,
  engine,
  active,
  items,
}: {
  threadId: string;
  engine: string;
  active: boolean;
  items: readonly Pick<ThreadItem, "ts">[];
}) {
  const [arrivedAt] = useState(() => Date.now());
  const [dismissed, setDismissed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Codex streams its usage into the log; Claude's is kept on the thread, so it is read once a turn.
  // A recent visit cannot qualify even at the shortest prompt-cache lifetime.
  const eligible = !dismissed && offerCompact({ engine, activeRun: active, items, arrivedAt });
  const logged = useThreadLogs((state) => state.logs[threadId]?.usage);
  const lastTs = items.at(-1)?.ts ?? "";
  const kept = useAsync(`compact-usage:${threadId}:${lastTs}`, (signal) => api.threadUsage(threadId, signal), { enabled: eligible && !logged });
  const usage = logged ?? kept.data ?? null;
  const commands = useAsync(`compact-commands:${threadId}`, (signal, context) => hasCompact(threadId, signal, context.force || context.background), {
    enabled: eligible,
    refreshOn: topics("models", `models:${engineOf(threadId)}`),
  });
  if (dismissed || !offerCompact({ engine, activeRun: active, items, arrivedAt, usage })) return null;
  // The lifetime decides the window, so nothing is offered before the kept report has been read.
  if (!logged && kept.status === "loading") return null;
  if (!commands.data) return null;
  const compact = () => {
    setBusy(true);
    setError(null);
    api.startRun(threadId, "/compact").then(
      () => {
        setDismissed(true);
        void useWorkspace.getState().refreshThread(threadId);
      },
      (failure: unknown) => {
        setError(`Couldn't compact. ${toFailure(failure).message}`);
        setBusy(false);
      },
    );
  };
  return (
    <p className="compact-offer" role="status">
      <span>{error ?? "Prompt cache expired. Compact before next turn?"}</span>
      <Button small disabled={busy} onClick={compact}>
        Compact
      </Button>
      <IconButton label="Dismiss compact offer" onClick={() => setDismissed(true)}>
        <X size={14} aria-hidden />
      </IconButton>
    </p>
  );
}

/** How long a run gets to answer Stop before Force stop is offered. */
export const FORCE_STOP_AFTER_MS = 3000;

/** A Stop the engine has not finished, and the way out once it stops answering. */
export function StopNotice({ threadId, runId }: { threadId: string; runId: string }) {
  const [late, setLate] = useState(false);
  const [forcing, setForcing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const timer = setTimeout(() => setLate(true), FORCE_STOP_AFTER_MS);
    return () => clearTimeout(timer);
  }, [runId]);
  if (!late) return null;
  const force = () => {
    setForcing(true);
    setError(null);
    api.forceStop(threadId).then(
      () => void useWorkspace.getState().refreshThread(threadId),
      (failure: unknown) => {
        setError(`Couldn't force stop. ${toFailure(failure).message}`);
        setForcing(false);
      },
    );
  };
  return (
    <p className="composer-banner" role="status">
      <TriangleAlert size={14} aria-hidden />
      <span>{error ?? "Not responding. Force stop kills processes."}</span>
      <Button small tone="quiet" disabled={forcing} onClick={force}>
        {forcing ? "Force stopping..." : "Force stop"}
      </Button>
    </p>
  );
}

/** Says why the selected engine can't run, where the person is about to send. */
export function ComposerBanners({ engine }: { engine: EngineStatus | null }) {
  if (!engine) return null;
  const problem = !engine.installed
    ? `${engine.name} isn't installed on this machine.`
    : engine.problem
      ? `${engine.name}: ${engine.problem}`
      : engine.auth === "logged_out"
        ? `${engine.name} is signed out. Sign in from its own terminal.`
        : engine.updating
          ? `${engine.name} is updating. Wait for the update to finish.`
          : null;
  if (!problem) return null;
  return (
    <p className="composer-banner" role="status">
      <TriangleAlert size={14} aria-hidden />
      {problem}
    </p>
  );
}

const windowsOf = (report: EngineLimits | null): EngineLimits["windows"] => report?.windows ?? [];

/** The `/usage-limits` result, above the composer until dismissed. */
export function InlineLimits({ threadId, onClose }: { threadId: string; onClose(): void }) {
  const limits = useAsync(`thread-limits:${threadId}`, (signal, context) => readLimits(limitsKey(engineOf(threadId), threadId), (force) => api.threadLimits(threadId, signal, force), { force: context.force, signal }), { fresh: true, keepOnManual: true, refreshOn: limitsRefreshOn(topics("limits", `limits:${engineOf(threadId)}`), () => limitsKey(engineOf(threadId), threadId)) });
  const windows = windowsOf(limits.data);
  const checked = useLimitsChecked(limitsKey(engineOf(threadId), threadId), limits);
  return (
    <section className="composer-panel" aria-label="Usage limits">
      <header>
        <strong>Usage limits</strong>
        <LimitsAge checked={checked} />
        <LimitsRefresh checked={checked} onRefresh={() => void limits.reloadNow()} />
        <IconButton label="Close usage limits" onClick={onClose}>
          <X size={14} aria-hidden />
        </IconButton>
      </header>
      {limits.status === "loading" ? <p>Checking limits...</p> : null}
      {limits.status === "error" && !limits.data ? <p>Couldn't read limits. {limits.error.message}</p> : null}
      {limits.status === "ready" && windows.length === 0 ? <p>No limits reported.</p> : null}
      {windows.map((window, at) => (
        <p key={at}>
          {window.label}: {Math.round(window.used_percent)}% used
          {window.resets_at ? `, resets ${relativeTime(window.resets_at).toLowerCase()}` : ""}
        </p>
      ))}
      <LimitsFailure checked={checked} onRetry={() => void limits.reloadNow()} />
    </section>
  );
}

export function StashDrawer({
  entries,
  onRestore,
  onDelete,
  onClose,
}: {
  entries: readonly StashedPrompt[];
  onRestore(id: string): void;
  onDelete(id: string): void;
  onClose(): void;
}) {
  return (
    <section className="composer-panel" aria-label="Stashed prompts">
      <header>
        <strong>Stashed prompts</strong>
        <IconButton label="Close stash" onClick={onClose}>
          <X size={14} aria-hidden />
        </IconButton>
      </header>
      <ul>
        {entries.map((entry) => (
          <li key={entry.id}>
            <button type="button" className="stash-restore" onClick={() => onRestore(entry.id)}>
              {entry.text}
            </button>
            <IconButton label="Delete stash" onClick={() => onDelete(entry.id)}>
              <X size={14} aria-hidden />
            </IconButton>
          </li>
        ))}
      </ul>
    </section>
  );
}
