import { Bot, ChevronDown, ChevronRight, GitPullRequest, Globe, SquareTerminal } from "lucide-react";
import { useId, useRef, useState, type KeyboardEvent } from "react";
import type {
  BackgroundWorkGroupKind,
  BackgroundWorkItem,
  BackgroundWorkSummary,
} from "./backgroundWorkModel";
import "./backgroundWorkStrip.css";

export interface BackgroundWorkStripProps {
  summary: BackgroundWorkSummary | null;
  onSelectItem: (item: BackgroundWorkItem) => void;
  defaultExpanded?: boolean;
}

function itemIcon(item: BackgroundWorkItem) {
  if (item.group === "subagents") return <Bot size={14} className="bg-work-item-icon" aria-hidden />;
  if (item.group === "pulls") return <GitPullRequest size={14} className="bg-work-item-icon" aria-hidden />;
  if (item.target.kind === "server") return <Globe size={14} className="bg-work-item-icon" aria-hidden />;
  return <SquareTerminal size={14} className="bg-work-item-icon" aria-hidden />;
}

function groupIcon(kind: BackgroundWorkGroupKind) {
  if (kind === "subagents") return <Bot size={12} aria-hidden />;
  if (kind === "pulls") return <GitPullRequest size={12} aria-hidden />;
  return <SquareTerminal size={12} aria-hidden />;
}

function BackgroundWorkStripInner({
  summary,
  onSelectItem,
  defaultExpanded,
}: {
  summary: BackgroundWorkSummary;
  onSelectItem: (item: BackgroundWorkItem) => void;
  defaultExpanded: boolean;
}) {
  const [expanded, setExpanded] = useState(defaultExpanded);
  const panelId = useId();
  const toggleRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);

  const handleStripKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (!expanded) return;

    if (event.key === "Escape") {
      event.preventDefault();
      setExpanded(false);
      toggleRef.current?.focus();
      return;
    }

    if (
      event.key !== "ArrowDown" &&
      event.key !== "ArrowUp" &&
      event.key !== "Home" &&
      event.key !== "End"
    ) {
      return;
    }

    const items = Array.from(
      panelRef.current?.querySelectorAll<HTMLButtonElement>("[data-bg-work-item]") ?? [],
    );
    if (items.length === 0) return;

    const currentIndex = items.findIndex((el) => el === document.activeElement);
    // From the toggle pill, ArrowDown enters the list at the first item.
    if (document.activeElement === toggleRef.current) {
      if (event.key !== "ArrowDown") return;
      event.preventDefault();
      items[0]?.focus();
      return;
    }

    if (currentIndex < 0) return;

    event.preventDefault();
    let nextIndex = 0;
    if (event.key === "ArrowDown") {
      nextIndex = (currentIndex + 1) % items.length;
    } else if (event.key === "ArrowUp") {
      nextIndex = currentIndex === 0 ? items.length - 1 : currentIndex - 1;
    } else if (event.key === "Home") {
      nextIndex = 0;
    } else if (event.key === "End") {
      nextIndex = items.length - 1;
    }
    items[nextIndex]?.focus();
  };

  return (
    <div
      className="bg-work-strip"
      data-background-work-strip="true"
      onKeyDown={handleStripKeyDown}
    >
      <button
        ref={toggleRef}
        type="button"
        className="bg-work-pill"
        aria-expanded={expanded}
        aria-controls={expanded ? panelId : undefined}
        onClick={() => setExpanded((open) => !open)}
      >
        <span className="bg-work-pill-dot" aria-hidden />
        <span className="bg-work-pill-text">{summary.summaryText}</span>
        {expanded ? (
          <ChevronDown size={13} className="bg-work-pill-chevron" aria-hidden />
        ) : (
          <ChevronRight size={13} className="bg-work-pill-chevron" aria-hidden />
        )}
      </button>

      {expanded ? (
        <div
          ref={panelRef}
          id={panelId}
          className="bg-work-panel"
          role="region"
          aria-label="Background work"
        >
          {summary.groups.map((group) => (
            <div
              key={group.kind}
              className="bg-work-group"
              role="group"
              aria-label={group.label}
              data-bg-work-group={group.kind}
            >
              <div className="bg-work-group-head">
                {groupIcon(group.kind)}
                <span>{group.label}</span>
              </div>
              <ul className="bg-work-list">
                {group.items.map((item) => (
                  <li key={item.target.kind === "subagent" ? JSON.stringify([item.id, item.target.parentToolCallId, item.target.agentThreadId]) : item.id}>
                    <button
                      type="button"
                      className="bg-work-item"
                      data-bg-work-item={item.id}
                      onClick={() => onSelectItem(item)}
                    >
                      <span className="bg-work-item-main">
                        {itemIcon(item)}
                        <span className="bg-work-item-text">
                          <span className="bg-work-item-title">{item.title}</span>
                          {item.subtitle ? (
                            <span className="bg-work-item-sub">{item.subtitle}</span>
                          ) : null}
                        </span>
                      </span>
                      <span className="bg-work-item-status" data-tone={item.tone}>
                        {item.statusLabel}
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          ))}
        </div>
      ) : null}
    </div>
  );
}

/**
 * Compact expandable inline strip directly under the thread status line.
 * Renders nothing when `summary` is null so quiet threads show zero clutter,
 * and unmounts inner state so re-appearing work starts collapsed.
 */
export function BackgroundWorkStrip({
  summary,
  onSelectItem,
  defaultExpanded = false,
}: BackgroundWorkStripProps) {
  if (!summary || summary.totalCount === 0) return null;
  return (
    <BackgroundWorkStripInner
      summary={summary}
      onSelectItem={onSelectItem}
      defaultExpanded={defaultExpanded}
    />
  );
}
