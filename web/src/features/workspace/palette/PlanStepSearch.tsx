import { ArrowLeft, CheckCircle2, Circle, Search } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import type { SessionPlanStepMatch } from "../../../generated/SessionPlanStepMatch";
import { AWAKE } from "../../../lib/dataRefresh";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { openPlanStep } from "../../../product/state/planStep";
import { NativeButton } from "../../../ui/native";
import { searchPlanSteps } from "../api";
import { usePlanSearch } from "./usePlanSearch";

interface Props {
  source: { id: string; project: string };
  available: boolean;
  onBack(): void;
  onClose(): void;
}

function sameMatch(left: SessionPlanStepMatch, right: SessionPlanStepMatch) {
  return left.thread_id === right.thread_id && left.plan_id === right.plan_id && left.revision === right.revision &&
    left.step_id === right.step_id && left.title === right.title && left.completed === right.completed;
}

/** This input is isolated from ordinary Quick jump, whose message search uses a URL query. */
export function PlanStepSearch({ source, available, onBack, onClose }: Props) {
  const [value, setValue] = useState("");
  const [active, setActive] = useState(0);
  const [notice, setNotice] = useState("");
  const [stale, setStale] = useState(false);
  const [busy, setBusy] = useState(false);
  const selection = useRef<AbortController | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const query = value.trim();
  const length = [...query].length;
  const enabled = available && length >= 2 && length <= 100;
  const plans = usePlanSearch(enabled);
  const key = JSON.stringify([source.project, enabled ? query : null]);
  const read = useAsync(key, async (signal) => {
    await new Promise((done) => setTimeout(done, 250));
    if (signal.aborted) return null;
    const result = await searchPlanSteps(source.project, { query }, signal);
    return { key, result };
  }, { enabled, fresh: true, refreshOn: (topic) => topic === AWAKE || topic.startsWith("session-plan:") });
  const result = enabled && read.data?.key === key ? read.data.result : null;
  const matches = (result?.matches ?? []).flatMap((hit) => {
    if (stale) return [];
    const owner = plans.rows.find(({ plan }) => plan.thread_id === hit.thread_id && plan.plan_id === hit.plan_id && plan.revision === hit.revision);
    return owner ? [{ hit, owner }] : [];
  });
  const owners = JSON.stringify(plans.rows.map(({ plan }) => [plan.thread_id, plan.plan_id, plan.revision]));
  const index = Math.min(active, matches.length - 1);
  useLayoutEffect(() => {
    list.current?.querySelector<HTMLElement>("[data-active]")?.scrollIntoView?.({ block: "nearest" });
  }, [index]);
  useLayoutEffect(() => {
    setBusy(false);
    setNotice("");
    setStale(false);
    return () => { selection.current?.abort(); selection.current = null; };
  }, [key, result, owners]);

  const choose = async (hit: SessionPlanStepMatch) => {
    if (!enabled || selection.current) return;
    const controller = new AbortController();
    selection.current = controller;
    setBusy(true);
    setNotice("");
    try {
      const checked = await searchPlanSteps(source.project, { query, selection: hit }, controller.signal);
      if (controller.signal.aborted) return;
      if (checked.matches.length === 1 && checked.matches[0] && sameMatch(checked.matches[0], hit) &&
          openPlanStep(source.id, source.project, hit)) {
        onClose();
        return;
      }
      setStale(true);
      setNotice("This step changed or is no longer available. Search again.");
    } catch (cause) {
      if (controller.signal.aborted) return;
      setStale(true);
      setNotice([401, 403, 404, 409].includes(toFailure(cause).status)
        ? "This step is no longer available."
        : "Couldn’t verify this step. Try again.");
    } finally {
      if (!controller.signal.aborted) {
        selection.current = null;
        setBusy(false);
      }
    }
  };

  const hint = !available ? "This project is no longer available for step search."
    : length < 2 ? "Enter at least 2 characters to search this project."
    : length > 100 ? "Use 100 characters or fewer."
    : plans.failed || read.status === "error" ? "Couldn’t search plan steps."
    : plans.loading || !result ? "Searching plan steps…"
    : busy ? "Checking this step…" : notice || (matches.length ? "" : "No matching steps");
  const activeId = index >= 0 && matches[index] ? `step-match-${index}` : undefined;
  return <>
    <div className="palette-search">
      <NativeButton size="sm" variant="ghost" icon={<ArrowLeft size={14} aria-hidden />} onClick={onBack}>Back</NativeButton>
      <Search size={16} aria-hidden />
      <input autoFocus role="combobox" aria-expanded aria-controls="step-matches" aria-activedescendant={activeId} aria-label="Search plan steps"
        autoComplete="off" spellCheck={false} placeholder="Search plan steps" value={value}
        onChange={(event) => { setValue(event.target.value); setActive(0); }}
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing || !matches.length) return;
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            setActive((index + (event.key === "ArrowDown" ? 1 : -1) + matches.length) % matches.length);
          } else if (event.key === "Enter") {
            event.preventDefault();
            const row = matches[index];
            if (row) void choose(row.hit);
          }
        }} />
    </div>
    <div className="palette-list" ref={list}>
      <div className="palette-group">Plan steps</div>
      {hint && <p className="sidebar-empty" role="status">{hint}</p>}
      {available && enabled && (stale || plans.failed || read.status === "error") &&
        <NativeButton size="sm" onClick={() => { void plans.retry(); void read.reload(); }}>Search again</NativeButton>}
      {result?.partial && !stale && <p className="sidebar-empty" role="status">Showing limited results. Refine your search.</p>}
      <div id="step-matches" role="listbox" aria-label="Plan steps">
      {matches.map(({ hit, owner: { project, thread, plan } }, at) => {
        const Icon = hit.completed ? CheckCircle2 : Circle;
        const context = `Open session · ${project} · ${thread.title}`;
        const count = `${plan.completed_steps}/${plan.total_steps}`;
        return <button key={JSON.stringify([thread.id, hit.step_id])} id={`step-match-${at}`} type="button"
          role="option" aria-selected={at === index}
          data-active={at === index || undefined} aria-label={`${hit.title} · ${hit.completed ? "Complete" : "Open"} · ${context} · ${count}`}
          onMouseEnter={() => setActive((prev) => (prev === at ? prev : at))} onClick={() => void choose(hit)}>
          <Icon size={16} aria-hidden />
          <span className="palette-context"><span className="palette-title">{hit.title}</span><small>{context}</small></span>
          <span>{count}</span>
        </button>;
      })}
      </div>
    </div>
    <footer className="palette-foot"><span><kbd>↑</kbd><kbd>↓</kbd> Navigate</span><span><kbd>Enter</kbd> Select</span><span><kbd>Esc</kbd> Back</span></footer>
  </>;
}
