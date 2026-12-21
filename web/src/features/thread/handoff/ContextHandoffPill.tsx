import { AlertCircle, ArrowRightLeft, Check, ChevronRight, Pin } from "lucide-react";
import { useId, useState, type FormEvent } from "react";
import { toFailure } from "../../../lib/useAsync";
import { formatHandoffSummary, handoffEngineLabel, handoffStrategyLabel } from "../../../product/timeline/handoff";
import type { ContextHandoffTimelineItem } from "../../../product/timeline/types";
import { Button } from "../../../ui/controls";
import { useOpenState } from "../../../ui/openState";
import { pinHandoffConstraint } from "../api";
import { useThreadOfTimeline } from "../timeline/timelineThread";

const ITEM_KIND_LABELS: Readonly<Record<string, string>> = {
  user_message: "User",
  assistant_message: "Assistant",
  command_execution: "Command",
  file_change: "File change",
  error: "Error",
  proposed_plan: "Proposed plan",
  run_interrupt_result: "Interrupt",
  pinned_constraint: "Pinned",
  active_plan: "Active plan",
};

function itemKindLabel(kind: string, role: string | null): string {
  const normalized = kind.trim().toLowerCase();
  if (Object.hasOwn(ITEM_KIND_LABELS, normalized)) return ITEM_KIND_LABELS[normalized]!;
  if (role?.trim()) return role.trim();
  return kind.replace(/[_-]+/g, " ");
}

function engineRouteLabel(source: string | null, target: string | null): string | null {
  const from = source ? handoffEngineLabel(source) : null;
  const to = target ? handoffEngineLabel(target) : null;
  if (from && to) return from === to ? `${to} (new session)` : `${from} → ${to}`;
  if (to) return `→ ${to}`;
  if (from) return `from ${from}`;
  return null;
}

export function ContextHandoffPill({ item }: { item: ContextHandoffTimelineItem }) {
  const threadId = useThreadOfTimeline();
  const [open, setOpen] = useOpenState(`handoff:${item.key}`, false);
  const [pinText, setPinText] = useState("");
  const [pinning, setPinning] = useState(false);
  const [pinSuccess, setPinSuccess] = useState(false);
  const [pinError, setPinError] = useState<string | null>(null);
  const panelId = useId();
  const inputId = useId();

  const summary = formatHandoffSummary(item);
  const strategyLabel = handoffStrategyLabel(item.strategy);
  const routeLabel = engineRouteLabel(item.sourceEngine, item.targetEngine);
  const budgetText = item.tokenBudget > 0
    ? `${item.estimatedTokens.toLocaleString()} / ${item.tokenBudget.toLocaleString()} tokens`
    : `${item.estimatedTokens.toLocaleString()} tokens`;
  const usageRatio = item.tokenBudget > 0
    ? Math.max(0, Math.min(100, Math.round((item.estimatedTokens / item.tokenBudget) * 100)))
    : 0;

  const handlePinSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const trimmed = pinText.trim();
    if (!threadId || !trimmed || pinning) return;
    setPinning(true);
    setPinError(null);
    setPinSuccess(false);
    try {
      await pinHandoffConstraint(threadId, trimmed);
      setPinText("");
      setPinSuccess(true);
    } catch (failure: unknown) {
      setPinError(toFailure(failure).message);
    } finally {
      setPinning(false);
    }
  };

  return (
    <div className="handoff-mark" data-minimap={item.key}>
      <div className="handoff-divider">
        <span className="handoff-line" aria-hidden />
        <button
          type="button"
          className="handoff-pill"
          aria-expanded={open}
          aria-controls={panelId}
          onClick={() => setOpen(!open)}
        >
          <ArrowRightLeft size={13} aria-hidden />
          <span className="handoff-pill-text">{summary}</span>
          <ChevronRight
            size={13}
            className="handoff-chev"
            data-open={open ? "true" : undefined}
            aria-hidden
          />
        </button>
        <span className="handoff-line" aria-hidden />
      </div>
      {open ? (
        <section id={panelId} className="handoff-panel" aria-label="Context handoff inspection">
          <div className="handoff-panel-head">
            <span className="handoff-strategy">{strategyLabel}</span>
            {routeLabel ? <span className="handoff-route">{routeLabel}</span> : null}
            <span className="handoff-budget">{budgetText}</span>
          </div>
          {item.tokenBudget > 0 ? (
            <div className="handoff-meter" aria-hidden>
              <div className="handoff-meter-fill" style={{ width: `${usageRatio}%` }} />
            </div>
          ) : null}
          {item.summaryText ? <p className="handoff-summary">{item.summaryText}</p> : null}
          <div className="handoff-section">
            <p className="handoff-section-title">Carried items ({item.includedCount})</p>
            {item.includedItems.length > 0 ? (
              <ul className="handoff-items" aria-label="Carried items">
                {item.includedItems.map((entry) => (
                  <li key={entry.id} className="handoff-item-row">
                    <span className="handoff-item-kind">{itemKindLabel(entry.kind, entry.role)}</span>
                    <span className="handoff-item-text">{entry.text}</span>
                    {entry.truncated ? <span className="handoff-item-tag">Truncated</span> : null}
                  </li>
                ))}
              </ul>
            ) : (
              <p className="handoff-empty">
                {item.includedCount > 0
                  ? `${item.includedCount} ${item.includedCount === 1 ? "item" : "items"} carried in this handoff.`
                  : "No items carried."}
              </p>
            )}
          </div>
          <div className="handoff-section">
            <p className="handoff-section-title">Omitted ({item.omittedCount})</p>
            {item.omittedItemIds.length > 0 ? (
              <ul className="handoff-omitted" aria-label="Omitted item IDs">
                {item.omittedItemIds.map((omittedId) => (
                  <li key={omittedId}>
                    <code className="handoff-omitted-id">{omittedId}</code>
                  </li>
                ))}
              </ul>
            ) : (
              <p className="handoff-empty">
                {item.omittedCount > 0
                  ? `${item.omittedCount} ${item.omittedCount === 1 ? "item" : "items"} omitted.`
                  : "None omitted."}
              </p>
            )}
          </div>
          <form className="handoff-pin-form" onSubmit={(event) => void handlePinSubmit(event)}>
            <label className="handoff-pin-label" htmlFor={inputId}>
              <Pin size={12} aria-hidden />
              <span>Pin constraint for handoffs</span>
            </label>
            <div className="handoff-pin-row">
              <input
                id={inputId}
                type="text"
                className="handoff-pin-input"
                maxLength={4000}
                placeholder="Rule or constraint to carry across future handoffs…"
                value={pinText}
                disabled={pinning || !threadId}
                onChange={(event) => {
                  setPinText(event.target.value);
                  if (pinSuccess) setPinSuccess(false);
                  if (pinError) setPinError(null);
                }}
              />
              <Button small type="submit" disabled={pinning || !threadId || pinText.trim().length === 0}>
                {pinning ? "Pinning…" : "Pin constraint"}
              </Button>
            </div>
            {pinSuccess ? (
              <p className="handoff-pin-status" role="status">
                <Check size={13} aria-hidden />
                <span>Pinned constraint for future handoffs.</span>
              </p>
            ) : null}
            {pinError ? (
              <p className="handoff-pin-error" role="alert">
                <AlertCircle size={13} aria-hidden />
                <span>{pinError}</span>
              </p>
            ) : null}
          </form>
        </section>
      ) : null}
    </div>
  );
}
