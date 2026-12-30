import { Check, ChevronRight, Copy, Eye, FileText, Folder, Globe, GitFork, Image as ImageIcon, Loader2, Minus, Plug, Search, Square, SquarePen, SquareTerminal, X, AppWindow, Wrench, type LucideIcon } from "lucide-react";
import { ReturningWorkerCall } from "../background/workerReturn";
import { use, useEffect, useLayoutEffect, useRef, useState } from "react";
import { callDuration } from "../../../lib/format";
import { useLayoutWidth } from "../../../lib/useLayout";
import { callOutcome, traceTool, type CallOutcome } from "../../../product/timeline/toolTrace";
import type { ToolItem } from "../../../product/timeline/types";
import { useNow } from "../../../lib/useNow";
import { useRoute } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { Collapsible } from "../../../ui/Collapsible";
import { Button, IconButton } from "../../../ui/controls";
import { StatusPill } from "../../../ui/native";
import { useOpenControl, useOpenState } from "../../../ui/openState";
import { openActivityAt } from "../../panels";
import { ToolbarPopover } from "../../pulls";
import { HtmlRender } from "../tools/HtmlRender";
import { McpApp } from "../tools/McpApp";
import { SurfacedWorkflows, WorkflowCards } from "../prompts/WorkflowControls";
import { useExpandReveal } from "../timeline/foldControls";
import { useThreadOfTimeline, useTimelineRuns } from "../timeline/timelineThread";
import { callKind, callLabel, callMs, callState, commandText, isDroppedOutputNotice, meaningfulArgs, plain, runLabel, runOutcomes, type CallKind, type CallRun, type CallState } from "../tools/toolCalls";
import { crewStartDiskLow } from "../../crew";
import { Block } from "./blocks/Block";
import { useRunRow } from "../../codemode";
import { revealToolRow } from "./toolRowScroll";

const KIND_ICONS: Record<CallKind, LucideIcon> = {
  command: SquareTerminal,
  read: Eye,
  edit: SquarePen,
  create: FileText,
  search: Search,
  list: Folder,
  fetch: Globe,
  mcp: Plug,
  subagent: GitFork,
  image: ImageIcon,
  web: Globe,
  browser: AppWindow,
  other: Wrench,
};

/** The exit code a failed call adds after Failed: only the one the engine sent, never a made-up one. */
const failedExit = (item: ToolItem): string =>
  item.exitCode !== null && item.exitCode !== 0 ? ` · exit code ${item.exitCode}` : "";

/** True only when the run stopped the call before it answered; an answered older-log call keeps the bare word. */
const interruptedCall = (item: ToolItem, interrupted: boolean): boolean =>
  interrupted && !(item.done && item.result !== null);

/** The right side of a row as the design words it: the duration, or the outcome the engine did not report as success. */
function CallResult({ item, outcome, interrupted, ms }: { item: ToolItem; outcome: CallOutcome | null; interrupted: boolean; ms: number | null }) {
  if (outcome === "failed") {
    return (
      <span className="du">
        <span className="fail">Failed</span>
        {failedExit(item)}
      </span>
    );
  }
  if (outcome === "no-result") return <span className="du">No result reported · ended without one</span>;
  // An interrupted call names its cause; an answered older log or a lost state has none to name.
  if (outcome === "unknown") return <span className="du">{interruptedCall(item, interrupted) ? "Outcome unknown · run interrupted" : "Outcome unknown"}</span>;
  const text = ms === null ? null : callDuration(ms);
  return <span className="du">{text ?? ""}</span>;
}

/** The right side as plain text, for the row's spoken name. */
function resultText(item: ToolItem, outcome: CallOutcome | null, interrupted: boolean, ms: number | null): string {
  if (outcome === "failed") return `Failed${failedExit(item)}`;
  if (outcome === "no-result") return "No result reported · ended without one";
  if (outcome === "unknown") return interruptedCall(item, interrupted) ? "Outcome unknown · run interrupted" : "Outcome unknown";
  return ms === null ? "" : callDuration(ms);
}

/** The row's status for a reader who cannot see its mark: the label replaces the button's own content. */
function withState(label: string, state: CallState): string {
  // A label that already says "Running" does not say it twice.
  if (state === "running" && label.startsWith("Running")) return label;
  const word = state === "running" ? "running" : state === "failed" ? "failed" : state === "stopped" ? "stopped" : "";
  return word ? `${label}, ${word}` : label;
}

function StateIcon({ state, outcome = null, Icon, group = false }: { state: CallState; outcome?: CallOutcome | null; Icon: LucideIcon; group?: boolean }) {
  if (state === "running") return <Loader2 size={14} className="spin" role="img" aria-label="Working" />;
  if (outcome === "failed") return <X size={14} role="img" aria-label="Tool call failed" />;
  // A call the engine never answered keeps the quiet minus; only the row's words name the outcome.
  if (outcome === "no-result" || outcome === "unknown") return <Minus size={14} aria-hidden />;
  // A group keeps its kind icon; only a single failed call is marked with the cross.
  if (state === "failed" && !group) return <X size={14} role="img" aria-label="Tool call failed" />;
  if (state === "stopped") return group ? <Square size={14} role="img" aria-label="Stopped" /> : <Minus size={14} aria-hidden />;
  return <Icon size={14} aria-hidden />;
}

const stateClass = (state: CallState) => (state === "running" ? "s-run" : state === "failed" ? "s-fail" : state === "stopped" ? "s-stop" : "");
/** A group row is never drawn failed: its count says how many calls failed, and the failed call's own row is marked. */
const groupClass = (state: CallState) => (state === "failed" ? "" : stateClass(state));

/** Shows the full text under a row whose label was cut off, while the row has the pointer or focus. */
function useTip() {
  const [tip, setTip] = useState(false);
  const label = useRef<HTMLSpanElement>(null);
  const show = () => {
    const element = label.current;
    if (element && element.scrollWidth > element.clientWidth) setTip(true);
  };
  return { tip, label, props: { onMouseEnter: show, onFocus: show, onMouseLeave: () => setTip(false), onBlur: () => setTip(false) } };
}

function SheetCopyButton({ value }: { value: string }) {
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const copy = () => {
    if (!value) return;
    void navigator.clipboard
      ?.writeText(value)
      .then(() => {
        setCopied(true);
        clearTimeout(timer.current);
        timer.current = setTimeout(() => setCopied(false), 1500);
      })
      .catch(() => {});
  };
  return (
    <>
      {copied ? (
        <span className="tc-sheet-copied" role="status">
          Copied
        </span>
      ) : null}
      <IconButton label="Copy" title="Copy" disabled={!value} onClick={copy}>
        {copied ? <Check size={14} aria-hidden /> : <Copy size={14} aria-hidden />}
      </IconButton>
    </>
  );
}

/** One tool call: a row, and the block it opens (or a bottom sheet below 600 px). */
export function ToolCallRow({ item, live }: { item: ToolItem; live: boolean }) {
  const threadId = useThreadOfTimeline();
  const phone = useLayoutWidth() === "phone";
  const returning = use(ReturningWorkerCall) === item.callId;
  const [sheet, setSheet] = useState<{ anchor: HTMLElement; seq: number } | null>(null);
  const sheetSeq = useRef(0);
  const contextRuns = useTimelineRuns();
  const cwd = useWorkspace((s) => (threadId ? s.threads[threadId]?.cwd ?? null : null));
  const storeCancelled = useThreadLogs((s) => (threadId && item.runId ? s.logs[threadId]?.runs[item.runId]?.outcome === "cancelled" : false));
  const cancelled = (item.runId && contextRuns ? contextRuns[item.runId]?.outcome === "cancelled" : false) || storeCancelled;
  const surfaced = use(SurfacedWorkflows);
  // A Code Mode run is drawn from its run, not from the call: it can be paused or failed while the call itself finished.
  const codeRow = useRunRow(item, live);
  const callStateNow = callState(item, live, cancelled);
  const state: CallState = codeRow ? (codeRow.tone === "run" ? "running" : codeRow.tone === "fail" ? "failed" : "done") : callStateNow;
  // What the engine reported for this call; only a call still running has no outcome to read yet.
  const outcome = codeRow || state === "running" ? null : callOutcome(item, cancelled);
  const running = callStateNow === "running";
  const now = useNow(running);
  const ms = callMs(item, running ? now : null);
  const kind = callKind(item);
  const label = codeRow ? { ...callLabel(item, cwd), note: codeRow.note } : callLabel(item, cwd);
  const lowDisk = crewStartDiskLow(item);
  const Icon = KIND_ICONS[kind];
  const full = [label.verb, label.object, label.note].filter(Boolean).join(" ");
  const { tip, label: labelRef, props } = useTip();
  // The visible right side is the spoken one, except a running row that must also say it is running.
  const spoken = codeRow
    ? withState([full, codeRow.due].filter(Boolean).join(" "), state)
    : state === "running"
      ? withState([full, resultText(item, null, cancelled, ms)].filter(Boolean).join(" "), state)
      : [full, resultText(item, outcome, cancelled, ms)].filter(Boolean).join(" ");
  const command = kind === "command" ? traceTool(item).command : null;
  const rowClassName = `tcr ${codeRow?.tone === "wait" ? "s-wait" : stateClass(state)}`.trim();
  const summary = (
    <>
      <span className="tic">
        <StateIcon state={state} outcome={outcome} Icon={Icon} />
      </span>
      <span className="lb" ref={labelRef} data-command={command ?? undefined}>
        {label.verb ? <span className="tla">{label.verb}</span> : null}
        {label.object ? <span className={`tlb${label.fill ? " tlfill" : ""}`}>{label.object}</span> : null}
        {label.note ? <span className="tln">{label.note}</span> : null}
        {tip ? (
          <span className="tctip" role="tooltip">
            {full}
          </span>
        ) : null}
      </span>
      {lowDisk ? <span className="crew-tool-state">Not started</span> : null}
      {codeRow ? (
        <span className="du">{codeRow.tone === "wait" ? <span className="am">{codeRow.due}</span> : codeRow.due}</span>
      ) : (
        <CallResult item={item} outcome={outcome} interrupted={cancelled} ms={ms} />
      )}
      <span className="tcv">
        <ChevronRight size={14} aria-hidden />
      </span>
    </>
  );
  const runId = item.runId;
  const route = useRoute();
  const activity = (close?: () => void) => threadId && runId && !contextRuns && route.name === "thread" && route.id === threadId ? (
    <button type="button" className="bt tool-inspect" onClick={() => {
      close?.();
      openActivityAt(threadId, runId, item.seq);
    }}>View in Activity</button>
  ) : null;
  const sheetTitle = kind === "command" ? (commandText(item) || full) : full;
  const rawOut = item.result ?? item.output;
  const sheetCopyValue =
    rawOut && rawOut.trim() !== "" && !isDroppedOutputNotice(rawOut)
      ? plain(rawOut)
      : (command ?? (meaningfulArgs(item.args) || full));
  const sheetStatus = outcome === "failed" || state === "failed"
    ? <StatusPill tone="failed" label={`Failed${failedExit(item)}`} />
    : outcome === "no-result"
      ? <StatusPill tone="idle" label="No result" />
      : outcome === "unknown"
        ? <StatusPill tone="waiting" label="Outcome unknown" />
        : state === "running"
          ? <StatusPill tone="working" label="Running" />
          : state === "stopped"
            ? <StatusPill tone="idle" label="Stopped" />
            : null;
  return (
    <>
      {phone ? (
        <div className="tcw" data-live={running || undefined}>
          <button
            {...props}
            type="button"
            className={rowClassName}
            aria-label={spoken}
            data-worker-summary={item.callId}
            aria-haspopup="dialog"
            aria-expanded={sheet !== null}
            onFocus={(event) => {
              props.onFocus();
              if (sheet !== null) revealToolRow(event.currentTarget);
            }}
            onClick={(event) => {
              const target = event.currentTarget;
              const isClosing = sheet !== null && document.querySelector(".pulls-sheet[data-closing]") !== null;
              if (sheet && !isClosing) {
                setSheet(null);
              } else {
                sheetSeq.current += 1;
                setSheet({ anchor: target, seq: sheetSeq.current });
              }
            }}
          >
            {summary}
          </button>
        </div>
      ) : (
        <Collapsible
          className="tcw"
          persistId={`tool:${item.key}`}
          defaultOpen={returning}
          data-live={running || undefined}
          summaryClassName={rowClassName}
          summaryProps={{ ...props, "aria-label": spoken }}
          summary={summary}
        >
          <Block item={item} running={running} state={callStateNow} ms={ms} cwd={cwd} live={live} />
          {activity()}
        </Collapsible>
      )}
      {sheet ? (
        <ToolbarPopover
          key={sheet.seq}
          anchor={sheet.anchor}
          label={sheetTitle}
          layout="sheet"
          sheetMaxHeightRatio={0.8}
          closeNow={!phone}
          onClose={() => {
            const closedSeq = sheet.seq;
            const closingAnchor = sheet.anchor;
            setSheet((current) => (current?.seq === closedSeq ? null : current));
            if (closingAnchor.isConnected && document.activeElement === closingAnchor) {
              revealToolRow(closingAnchor);
            }
          }}
        >
          {(dismiss) => (
            <>
              <div className="pulls-sheet-top" data-sheet-handle>
                <span className="pulls-grab" aria-hidden />
                <div className="pulls-sheet-head tc-sheet-head">
                  <b title={sheetTitle}>{sheetTitle}</b>
                  {sheetStatus}
                  <div className="tc-sheet-actions">
                    <SheetCopyButton value={sheetCopyValue} />
                    <IconButton label="Close" onClick={dismiss}>
                      <X size={14} aria-hidden />
                    </IconButton>
                  </div>
                </div>
              </div>
              <div className="pulls-sheet-body tc-sheet-body">
                <Block item={item} running={running} state={callStateNow} ms={ms} cwd={cwd} live={live} onNavigate={dismiss} />
                {activity(dismiss)}
              </div>
            </>
          )}
        </ToolbarPopover>
      ) : null}
      {/* A published page is the result, so it stays visible with the details closed. */}
      <HtmlRender item={item} threadId={threadId} />
      <McpApp item={item} threadId={threadId} />
      {surfaced ? null : <WorkflowCards items={[item]} threadId={threadId} live={live} />}
    </>
  );
}

const TRAIL_STEP_WINDOW = 40;

/** Consecutive calls of one kind: a header, then the calls one indent in. One call is just its own row. */
export function TrailRun({ run, live }: { run: CallRun; live: boolean }) {
  const call = use(ReturningWorkerCall);
  const returning = !!call && run.items.some((item) => item.callId === call);
  const [open, setOpen] = useOpenState(`tg:${run.key}`, returning);
  const [shownCount, setShownCount] = useState(TRAIL_STEP_WINDOW);
  const [showAll, setShowAll] = useState(returning);
  const summaryRef = useRef<HTMLSpanElement>(null);
  const trailRef = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    trailRef.current = summaryRef.current?.closest<HTMLElement>(".tcw") ?? null;
  });
  const { peek } = useOpenControl();
  const threadId = useThreadOfTimeline();
  const contextRuns = useTimelineRuns();
  const runId = run.items[0]?.runId ?? null;
  const storeCancelled = useThreadLogs((s) => (threadId && runId ? s.logs[threadId]?.runs[runId]?.outcome === "cancelled" : false));
  const cancelled = (runId && contextRuns ? contextRuns[runId]?.outcome === "cancelled" : false) || storeCancelled;
  const only = run.items[0];
  const states = run.items.map((item) => callState(item, live, cancelled));
  const runningCount = states.filter((itemState) => itemState === "running").length;
  const running = runningCount > 0;
  const failedAt = states.indexOf("failed");
  const state: CallState = running ? "running" : failedAt >= 0 ? "failed" : states.includes("stopped") ? "stopped" : "done";
  const now = useNow(running);
  const total = run.items.reduce<number | null>((sum, item) => {
    const ms = callMs(item, callState(item, live, cancelled) === "running" ? now : null);
    return ms === null ? sum : (sum ?? 0) + ms;
  }, null);
  const cwd = useWorkspace((s) => (threadId ? s.threads[threadId]?.cwd ?? null : null));
  // When a second call joins a row someone opened, the new group opens with it rather than hiding it.
  // Keyed off what the thread remembers, not what is mounted: a group nobody has opened or closed yet.
  const count = run.items.length;
  useEffect(() => {
    if (count >= 2 && peek(`tg:${run.key}`) === undefined && run.items.some((item) => peek(`tool:${item.key}`) === true)) setOpen(true);
  }, [count, run.key, run.items, peek, setOpen]);
  const isLarge = count > TRAIL_STEP_WINDOW;
  const runningIndex = states.indexOf("running");
  let startIndex = 0;
  if (isLarge && !showAll && count > shownCount) {
    startIndex = count - shownCount;
    if (runningIndex >= 0 && runningIndex < startIndex) startIndex = runningIndex;
  }
  const hiddenCount = startIndex;
  const markExpandFocus = useExpandReveal(trailRef, hiddenCount, () => { setOpen(true); setShowAll(true); }, ".tk button.tcr", count > 1);
  if (!only) return null;
  if (count === 1) return <ToolCallRow item={only} live={live} />;
  const label = runLabel(run, runningCount);
  const Icon = KIND_ICONS[run.kind];
  const current = run.items[states.lastIndexOf("running")];
  const lead = !open && running && current ? "Running" : label.verb;
  // Only a call still running is named on a collapsed row; a failed call never replaces the count,
  // so the row keeps "Ran 6 commands" and says how many of them did not succeed. The open list names each.
  const detail = !open && running && current ? callLabel(current, cwd).object : null;
  const outcomes = detail ? null : runOutcomes(run, live, cancelled);
  const duration = total === null ? "" : callDuration(total);
  const command = detail && run.kind === "command" ? detail : undefined;
  const visibleItems = startIndex > 0 ? run.items.slice(startIndex) : run.items;
  const stepBatch = Math.min(TRAIL_STEP_WINDOW, hiddenCount);
  return (
    <Collapsible
      open={open}
      onOpenChange={setOpen}
      className="tcw"
      summaryClassName={`tcr ${groupClass(state)}`.trim()}
      summaryProps={{
        "aria-label": withState(
          [lead, detail, outcomes ? `· ${outcomes.text}` : null, !detail && label.note ? `· ${label.note}` : null, duration].filter(Boolean).join(" "),
          outcomes?.failed && state === "failed" ? "done" : state,
        ),
        ...(isLarge && !open ? { "data-find-unmounted": "true" } : {}),
      }}
      summary={
        <>
          <span ref={summaryRef} className="tic">
            <StateIcon state={state} Icon={Icon} group />
          </span>
          <span className="lb" data-command={command}>
            <span className="tla">
              {lead}
              {outcomes ? (
                <>
                  {" · "}
                  <span className={outcomes.failed ? "tla-fail" : undefined}>{outcomes.text}</span>
                </>
              ) : null}
            </span>
            {detail ? <span className="tlb tlfill">{detail}</span> : null}
            {!detail && label.note ? <span className="tln">· {label.note}</span> : null}
          </span>
          <span className="du">{duration}</span>
          <span className="tcv">
            <ChevronRight size={14} aria-hidden />
          </span>
        </>
      }
    >
      {!isLarge || open ? (
        <div className="tk">
          {hiddenCount > 0 ? (
            <Button
              small
              tone="quiet"
              data-find-expand="true"
              onClick={(event) => {
                const next = (run.items.length - startIndex) + TRAIL_STEP_WINDOW;
                if (next >= run.items.length) { markExpandFocus(event); setShowAll(true); }
                else setShownCount(next);
              }}
            >
              Show earlier {stepBatch} {stepBatch === 1 ? "step" : "steps"} ({hiddenCount} hidden)
            </Button>
          ) : null}
          {visibleItems.map((item) => (
            <ToolCallRow key={item.key} item={item} live={live} />
          ))}
        </div>
      ) : null}
    </Collapsible>
  );
}

/** Rows a person moves between with the arrow keys. */
export function trailKeys(event: React.KeyboardEvent<HTMLElement>, onCopied?: () => void) {
  const target = event.target as HTMLElement;
  if (!target.matches("button.tcr")) return;
  const root = event.currentTarget;
  const rows = [...root.querySelectorAll<HTMLButtonElement>("button.tcr")].filter((row) => !row.closest("[hidden]"));
  const at = rows.indexOf(target as HTMLButtonElement);
  const open = target.getAttribute("aria-expanded") === "true";
  switch (event.key) {
    case "ArrowDown": {
      event.preventDefault();
      const next = rows[Math.min(at + 1, rows.length - 1)];
      if (next) {
        next.focus({ preventScroll: true });
        revealToolRow(next);
      }
      break;
    }
    case "ArrowUp": {
      event.preventDefault();
      const prev = rows[Math.max(at - 1, 0)];
      if (prev) {
        prev.focus({ preventScroll: true });
        revealToolRow(prev);
      }
      break;
    }
    case "ArrowRight":
      if (!open) {
        event.preventDefault();
        target.click();
      }
      break;
    case "ArrowLeft":
      if (open) {
        event.preventDefault();
        target.click();
      }
      break;
    case "c":
    case "C": {
      if (event.metaKey || event.ctrlKey || event.altKey) break;
      const command = target.querySelector<HTMLElement>("[data-command]")?.dataset.command;
      if (command) {
        event.preventDefault();
        void navigator.clipboard?.writeText(command).then(() => onCopied?.());
      }
      break;
    }
  }
}
