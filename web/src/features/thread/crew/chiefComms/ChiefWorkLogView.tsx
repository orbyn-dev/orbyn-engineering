import { ChevronRight } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Thread } from "../../../../api/types";
import { clockTime, fullTime } from "../../../../lib/format";
import { useLayoutWidth } from "../../../../lib/useLayout";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useUi } from "../../../../product/state/ui";
import { emptyLog } from "../../../../product/timeline/projection";
import { Empty } from "../../../../product/ui/states";
import { Button } from "../../../../ui/controls";
import { OpenStateScope } from "../../../../ui/openState";
import { BotFace, resolveConfiguredBotAvatar, useCrewProfiles } from "../../../crew";
import { clearWorkLogTarget, useWorkLogTarget } from "../../../panels";
import { Reasoning } from "../../timeline/items";
import { TimelineThread } from "../../timeline/timelineThread";
import { transcriptFor } from "../../timeline/transcriptRegistry";
import { ToolCallRow } from "../../trail/ToolTrail";
import {
  WORK_LOG_FILTERS, buildWorkLogRuns, filterWorkLogRuns, hasChiefWorkLogData, isChiefEligibleThread,
  type WorkLogEntry, type WorkLogFilter, type WorkLogRunGroup,
} from "./chiefWorkLogModel";
import { openChiefActivity } from "./openChiefActivity";
import { focusIfDropped } from "../../focus/focusRestore";
import "./chiefComms.css";

const KIND_LABELS: Record<string, string> = { update: "Update", question: "Question", final: "Final" };
const NOTICE_CODE_LABELS: Record<string, string> = {
  "crew.chief_empty_notice": "No update posted",
  "permission.denied": "Permission denied",
};
const formatNoticeText = (text: string) => text.replace(/\s*Open Activity to inspect\.?/i, "").trim();
type TimeFormat = Parameters<typeof clockTime>[1];

function EntryTime({ ts, format }: { ts: string; format: TimeFormat }) {
  const clock = clockTime(ts, format);
  return clock ? <time className="chief-wl-time" dateTime={ts} title={fullTime(ts)}>{clock}</time> : null;
}

function WorkLogEntryRow({
  entry, live, format, onJumpToChat,
}: { entry: WorkLogEntry; live: boolean; format: TimeFormat; onJumpToChat: (messageId: string) => void }) {
  switch (entry.kind) {
    case "scratchpad":
      return (
        <article className="chief-wl-card scratchpad" data-worklog-entry="internal-text" data-event-type="chief.internal_text">
          <div className="chief-wl-card-head">
            <b>Private scratchpad</b>
            {entry.item.truncated ? <span className="chief-wl-pill" data-tone="warn" data-truncated="true">Truncated at 256 KiB</span> : null}
            <EntryTime ts={entry.ts} format={format} />
          </div>
          <p className="chief-wl-body">{entry.item.text}</p>
        </article>
      );
    case "reasoning":
      return <div className="chief-wl-primitive" data-worklog-entry="reasoning"><Reasoning item={entry.item} live={live} /></div>;
    case "tool":
      return <div className="chief-wl-primitive tc" data-worklog-entry="tool" data-tool-name={entry.item.name}><ToolCallRow item={entry.item} live={live} /></div>;
    case "wake":
      return (
        <article className="chief-wl-card" data-worklog-entry="wake">
          <div className="chief-wl-card-head">
            <b>Wake</b>
            <code className="chief-wl-mono">{`<${entry.tag}>`}</code>
            <EntryTime ts={entry.ts} format={format} />
          </div>
          <p className="chief-wl-body">{entry.summary}</p>
          {entry.rawText.length > entry.summary.length ? (
            <details className="chief-wl-raw"><summary>Show raw wake payload</summary><pre>{entry.rawText}</pre></details>
          ) : null}
        </article>
      );
    case "bot_result": {
      const tone = entry.item.status === "Failed" ? "danger" : entry.attention ? "warn" : "muted";
      return (
        <article className={`chief-wl-card${tone === "danger" ? " danger" : tone === "warn" ? " warn" : ""}`} data-worklog-entry="bot-result">
          <div className="chief-wl-card-head">
            <b>{entry.item.botName}</b>
            <span className="chief-wl-pill" data-tone={tone}>{entry.item.status}</span>
            {entry.item.needsPerson ? <span className="chief-wl-pill" data-tone="warn">Needs attention</span> : null}
            <EntryTime ts={entry.ts} format={format} />
          </div>
          {entry.item.error || entry.item.summary ? <p className="chief-wl-body">{entry.item.error ?? entry.item.summary}</p> : null}
        </article>
      );
    }
    case "comms": {
      const meta = entry.item.chiefMessage;
      const isFallback = meta?.kind === "fallback";
      const kindLabel = isFallback ? "Promoted fallback" : meta ? (KIND_LABELS[meta.kind] ?? meta.kind) : "Reply";
      const kindTone = meta?.kind === "question" || isFallback ? "warn" : "neutral";
      const sourceLabel = isFallback ? "Fallback" : meta ? "Chief message" : "Assistant";
      const jumpContext = meta?.headline ?? entry.item.text.slice(0, 48).trim();
      return (
        <article className="chief-wl-card comms" data-worklog-entry="comms" data-tool-name={meta && !isFallback ? "crew_tell_user" : undefined}>
          <div className="chief-wl-card-head">
            <span className="chief-wl-source">{sourceLabel}</span>
            <span className="chief-wl-pill" data-tone={kindTone}>{kindLabel}</span>
            {meta?.headline ? <span className="chief-wl-muted">{meta.headline}</span> : null}
            <EntryTime ts={entry.ts} format={format} />
            <button
              type="button"
              className="chief-wl-jump"
              data-jump-to-chat="true"
              aria-label={jumpContext ? `Jump to chat: ${jumpContext}` : "Jump to chat"}
              onClick={() => onJumpToChat(entry.messageId)}
            >
              Jump to chat
            </button>
          </div>
          <p className="chief-wl-body">{entry.item.text}</p>
        </article>
      );
    }
    case "notice": {
      const cardTone = entry.item.tone === "error" ? " danger" : entry.item.tone === "warn" ? " warn" : "";
      const pillTone = entry.item.tone === "error" ? "danger" : entry.item.tone === "warn" ? "warn" : "muted";
      const codeLabel = entry.item.code ? (NOTICE_CODE_LABELS[entry.item.code] ?? "Notice") : "Notice";
      return (
        <article className={`chief-wl-card${cardTone}`} data-worklog-entry="notice">
          <div className="chief-wl-card-head">
            <span className="chief-wl-pill" data-tone={pillTone}>{codeLabel}</span>
            <EntryTime ts={entry.ts} format={format} />
          </div>
          <p className="chief-wl-body">{formatNoticeText(entry.item.text)}</p>
        </article>
      );
    }
    case "silent_handoff":
      return (
        <article className="chief-wl-card" data-worklog-entry="silent-handoff">
          <div className="chief-wl-card-head">
            <span className="chief-wl-pill" data-tone="muted">Silent handoff</span>
            <EntryTime ts={entry.ts} format={format} />
          </div>
          <p className="chief-wl-body">
            {entry.delegatedBots.length > 0
              ? `Delegated to ${entry.delegatedBots.join(", ")} without interrupting chat.`
              : "Turn ended quietly while background work continues."}
          </p>
        </article>
      );
  }
}

function WorkLogRunCard({
  run, expanded, onToggle, format, onJumpToChat,
}: { run: WorkLogRunGroup; expanded: boolean; onToggle: () => void; format: TimeFormat; onJumpToChat: (messageId: string) => void }) {
  const clock = run.startedAt ? clockTime(run.startedAt, format) : "";
  const label = run.runNumber ? `Run #${run.runNumber}` : "Unattributed";
  return (
    <section className="chief-wl-run" data-worklog-run={run.runId || "unattributed"} data-open={expanded ? "true" : "false"} aria-label={label}>
      <button type="button" className="chief-wl-run-head" aria-expanded={expanded} onClick={onToggle}>
        <span className="chief-wl-run-lead">
          <ChevronRight size={14} className="chief-wl-chev" aria-hidden />
          {run.modeBadge.mode === "downgraded" ? (
            <span className="chief-wl-pill" data-tone={run.modeBadge.tone} data-worklog-mode={run.modeBadge.mode}>{run.modeBadge.label}</span>
          ) : null}
          {run.silentHandoff ? <span className="chief-wl-pill" data-tone="muted">Silent handoff</span> : null}
          {run.outcomeLabel ? <span className="chief-wl-pill" data-tone={run.outcomeTone}>{run.outcomeLabel}</span> : null}
        </span>
        <span className="chief-wl-run-meta">
          <span>{label}</span>
          {clock ? <time dateTime={run.startedAt} title={fullTime(run.startedAt)}>{clock}</time> : null}
        </span>
      </button>
      {expanded ? (
        <div className="chief-wl-list" data-worklog-timeline="true">
          {run.entries.length === 0
            ? <p className="chief-wl-muted">No private steps recorded for this run yet.</p>
            : run.entries.map((entry) => <WorkLogEntryRow key={entry.key} entry={entry} live={run.live} format={format} onJumpToChat={onJumpToChat} />)}
        </div>
      ) : null}
    </section>
  );
}

/** Chief Work Log inspector rendered inside the Activity -> Work log slot. */
export function ChiefWorkLogView({ threadId, activeRunId }: { threadId: string; activeRunId: string | null }) {
  const log = useThreadLogs((state) => state.logs[threadId] ?? emptyLog);
  const format = useUi((state) => state.timestampFormat);
  const phone = useLayoutWidth() === "phone";
  const workLogTarget = useWorkLogTarget(threadId);
  const rootRef = useRef<HTMLDivElement>(null);
  const allFilterBtnRef = useRef<HTMLButtonElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const clearFilterBtnRef = useRef<HTMLButtonElement>(null);
  const pendingFocusRef = useRef<{ threadId: string; target: "search" | "all" } | null>(null);
  const [filter, setFilter] = useState<WorkLogFilter>("all");
  const [query, setQuery] = useState("");
  const [toggledRuns, setToggledRuns] = useState<Readonly<Record<string, boolean>>>({});

  const runs = useMemo(() => buildWorkLogRuns(log, activeRunId), [log, activeRunId]);
  const { runs: visibleRuns, totalEntries, matchedEntries } = useMemo(() => filterWorkLogRuns(runs, filter, query), [runs, filter, query]);
  const isFiltered = filter !== "all" || query.trim().length > 0;
  const newestRunKey = runs[0]?.runId ?? null;

  useEffect(() => { pendingFocusRef.current = null; setToggledRuns({}); setFilter("all"); setQuery(""); }, [threadId]);

  useLayoutEffect(() => {
    const pending = pendingFocusRef.current;
    if (!pending || isFiltered) return;
    pendingFocusRef.current = null;
    if (pending.threadId !== threadId) return;
    focusIfDropped(pending.target === "search" ? searchInputRef.current ?? allFilterBtnRef.current : allFilterBtnRef.current ?? searchInputRef.current);
  }, [isFiltered, threadId]);

  useEffect(() => {
    if (!workLogTarget) return;
    if (workLogTarget.runId) {
      const targetId = workLogTarget.runId;
      setFilter("all");
      setQuery("");
      setToggledRuns((prev) => ({ ...prev, [targetId]: true }));
      requestAnimationFrame(() => {
        rootRef.current?.querySelector<HTMLElement>(`[data-worklog-run="${CSS.escape(targetId)}"]`)?.scrollIntoView?.({ block: "nearest" });
      });
    }
    clearWorkLogTarget(workLogTarget);
  }, [workLogTarget]);

  const jumpToChat = (messageId: string) => {
    if (phone || useUi.getState().panelMaximized) useUi.getState().closePanel();
    if (!transcriptFor(threadId)?.scrollToMessage?.(messageId)) useUi.getState().revealMessage(threadId, messageId);
  };

  return (
    <div className="chief-wl" ref={rootRef} data-worklog-view="true">
      {runs.length === 0 ? (
        <Empty title="No work log yet" />
      ) : (
        <>
          <div className="chief-wl-toolbar">
            <div className="chief-wl-filters" role="radiogroup" aria-label="Work log filter" data-worklog-filters={WORK_LOG_FILTERS.length}>
              {WORK_LOG_FILTERS.map((option, index) => (
                <button
                  key={option.id} ref={option.id === "all" ? allFilterBtnRef : undefined} type="button" className="chief-wl-chip" role="radio"
                  tabIndex={filter === option.id ? 0 : -1} aria-checked={filter === option.id}
                  onClick={() => setFilter(option.id)}
                  onKeyDown={(event) => {
                    const step = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1 : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 0;
                    if (!step) return;
                    event.preventDefault();
                    const next = (index + step + WORK_LOG_FILTERS.length) % WORK_LOG_FILTERS.length;
                    setFilter(WORK_LOG_FILTERS[next]!.id);
                    event.currentTarget.parentElement?.querySelectorAll("button")[next]?.focus();
                  }}
                >
                  {option.label}
                </button>
              ))}
            </div>
            <div className="chief-wl-search-row">
              <input ref={searchInputRef} type="search" className="chief-wl-search" aria-label="Search work log" placeholder="Search work log…"
                value={query} onChange={(event) => setQuery(event.target.value)} />
            </div>
            {isFiltered ? (
              <div className="chief-wl-matches">
                <span role="status">{matchedEntries} of {totalEntries} {totalEntries === 1 ? "entry" : "entries"}</span>
                <Button ref={clearFilterBtnRef} small tone="quiet" onClick={() => {
                  if (clearFilterBtnRef.current === document.activeElement) pendingFocusRef.current = { threadId, target: query.trim().length > 0 ? "search" : "all" };
                  setFilter("all"); setQuery("");
                }}>Clear filter</Button>
              </div>
            ) : null}
          </div>
          {visibleRuns.length === 0 ? <Empty title="Nothing matches this filter" /> : (
            <TimelineThread value={threadId}>
              <OpenStateScope value={`worklog:${threadId}`}>
                <div className="chief-wl-runs">
                  {visibleRuns.map((run) => {
                    const defaultOpen = isFiltered || run.live || run.runId === newestRunKey;
                    const expanded = toggledRuns[run.runId] ?? defaultOpen;
                    return (
                      <WorkLogRunCard
                        key={run.runId || "unattributed"} run={run} expanded={expanded} format={format} onJumpToChat={jumpToChat}
                        onToggle={() => setToggledRuns((prev) => ({ ...prev, [run.runId]: !(prev[run.runId] ?? defaultOpen) }))}
                      />
                    );
                  })}
                </div>
              </OpenStateScope>
            </TimelineThread>
          )}
        </>
      )}
    </div>
  );
}

/** Quiet 1-click jump row inside SessionPanel to open Chief's Work log without conflating Chief with Workers. */
export function ChiefWorkLogJumpRow({ thread, team }: { thread: Thread; team: boolean }) {
  const hasWorkLog = useThreadLogs((state) => hasChiefWorkLogData(state.logs[thread.id]));
  const globalProfile = useCrewProfiles((state) => state.global);
  const projectProfile = useCrewProfiles((state) => state.projects[thread.project_id]);
  if (!isChiefEligibleThread(thread) || (!team && !hasWorkLog)) return null;

  const avatar = resolveConfiguredBotAvatar(globalProfile, projectProfile, "chief_of_staff", "chief");
  return (
    <button
      type="button" className="chief-session-jump" data-session-chief-worklog="true"
      onClick={() => openChiefActivity(thread.id, thread.active_run?.id ?? null)}
    >
      <BotFace role="chief_of_staff" faceStyle={avatar.faceStyle} shape={avatar.silhouetteShape} color={avatar.colorHex} phaseSeed="chief" size={24} halo={false} animated={false} />
      <span className="chief-session-jump-copy">
        <b>Chief work log</b>
        <small>Private scratchpad, tools &amp; wakes</small>
      </span>
      <span className="chief-session-jump-cue">Activity<ChevronRight size={13} aria-hidden /></span>
    </button>
  );
}
