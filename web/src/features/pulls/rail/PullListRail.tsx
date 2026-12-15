import { useMemo, useRef, useState, type KeyboardEvent } from "react";
import { compactAge } from "../../../lib/format";
import { SearchPill } from "../../../ui/native";
import { detailsKey, type PullFilters, type PullRowEntry } from "../model/pullModel";

export interface PullListRailProps {
  rows: readonly PullRowEntry[];
  selected: { project: string; number: number; repo?: string };
  filters: PullFilters;
  onFilters(next: PullFilters): void;
  openCount: number;
  draftCount: number;
  loading: boolean;
  onRetry?(): void;
  projectName(id: string): string;
  onSelect(entry: PullRowEntry): void;
}

const RAIL_STATES = [
  { id: "open", label: "Open" },
  { id: "draft", label: "Drafts" },
  { id: "merged", label: "Merged" },
  { id: "closed", label: "Closed" },
] as const;

function statusKind(pull: PullRowEntry["pull"]): "open" | "draft" | "merged" | "closed" {
  if (pull.state === "merged") return "merged";
  if (pull.state === "closed") return "closed";
  return pull.draft ? "draft" : "open";
}

function checksTone(pull: PullRowEntry["pull"]): "pass" | "fail" | "pending" | null {
  if ((pull.checks?.failing ?? 0) > 0 || pull.checks_state === "fail") return "fail";
  if ((pull.checks?.running ?? 0) > 0 || pull.checks_state === "pending") return "pending";
  if ((pull.checks?.passing ?? 0) > 0 || pull.checks_state === "pass") return "pass";
  return null;
}

export function PullListRail({
  rows,
  selected,
  filters,
  onFilters,
  openCount,
  draftCount,
  loading,
  onRetry,
  projectName,
  onSelect,
}: PullListRailProps) {
  const [needle, setNeedle] = useState("");
  const listRef = useRef<HTMLUListElement>(null);

  const visible = useMemo(() => {
    const q = needle.trim().toLowerCase();
    if (!q) return rows;
    return rows.filter(({ pull, project_id, repo_name }) => {
      const hay = `#${pull.number} ${pull.title} ${pull.author ?? ""} ${pull.head} ${repo_name ?? projectName(project_id)}`.toLowerCase();
      return hay.includes(q);
    });
  }, [rows, needle, projectName]);

  const activeIndex = visible.findIndex(
    (entry) =>
      entry.project_id === selected.project &&
      entry.pull.number === selected.number &&
      (entry.repo_id ?? undefined) === selected.repo,
  );

  const isStateActive = (id: (typeof RAIL_STATES)[number]["id"]) => {
    if (id === "open") return filters.states.length === 1 && filters.states[0] === "open" && filters.draft === "all";
    if (id === "draft") return filters.states.length === 1 && filters.states[0] === "open" && filters.draft === "only";
    return filters.states.length === 1 && filters.states[0] === id && filters.draft === "all";
  };

  const applyState = (id: (typeof RAIL_STATES)[number]["id"]) => {
    if (id === "draft") onFilters({ ...filters, states: ["open"], draft: "only" });
    else onFilters({ ...filters, states: [id], draft: "all" });
  };

  const onListKeyDown = (event: KeyboardEvent<HTMLUListElement>) => {
    const target = event.target as HTMLElement | null;
    if (target?.closest("input, textarea, select, [contenteditable='true'], [role='dialog']")) return;
    if (visible.length === 0) return;

    const items = listRef.current?.querySelectorAll<HTMLElement>("[role='option']");
    if (!items || items.length === 0) return;
    const focusedIndex = Array.from(items).findIndex((el) => el === document.activeElement);
    const current = focusedIndex >= 0 ? focusedIndex : Math.max(activeIndex, 0);

    if (event.key === "ArrowDown") {
      event.preventDefault();
      const next = Math.min(current + 1, visible.length - 1);
      items[next]?.focus();
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      const prev = Math.max(current - 1, 0);
      items[prev]?.focus();
    } else if (event.key === "Enter" && focusedIndex >= 0) {
      event.preventDefault();
      const entry = visible[focusedIndex];
      if (entry) onSelect(entry);
    }
  };

  return (
    <aside className="pulls-rail" role="region" aria-label="Pull requests list">
      <div className="pulls-rail-head">
        <SearchPill
          value={needle}
          onChange={setNeedle}
          placeholder="Filter pull requests…"
          ariaLabel="Filter pull requests"
          className="pulls-rail-search"
        />
        <div className="pulls-rail-filters" role="group" aria-label="Pull request state">
          {RAIL_STATES.map((item) => {
            const count = item.id === "open" ? openCount : item.id === "draft" ? draftCount : null;
            return (
              <button
                key={item.id}
                type="button"
                className="pulls-rail-pill"
                aria-pressed={isStateActive(item.id)}
                onClick={() => applyState(item.id)}
              >
                {item.label}
                {count !== null && !loading ? <span className="pulls-rail-pill-count">{count}</span> : null}
              </button>
            );
          })}
        </div>
      </div>
      {onRetry && <div className="pulls-rail-empty" role="alert">
        Couldn’t load pull requests. <button type="button" className="btn btn-small" onClick={onRetry}>Retry</button>
      </div>}
      <ul
        ref={listRef}
        className="pulls-rail-list"
        role="listbox"
        aria-label="Pull requests"
        onKeyDown={onListKeyDown}
      >
        {visible.length === 0 && !onRetry ? (
          <li className="pulls-rail-empty" role="presentation">
            {loading ? "Loading pull requests…" : "No matching pull requests"}
          </li>
        ) : (
          visible.map((entry, idx) => {
            const { project_id, repo_id, pull } = entry;
            const key = detailsKey(project_id, pull.number, repo_id);
            const isSelected =
              project_id === selected.project &&
              pull.number === selected.number &&
              (repo_id ?? undefined) === selected.repo;
            const state = statusKind(pull);
            const checks = checksTone(pull);
            return (
              <li
                key={key}
                role="option"
                className="pulls-rail-item"
                aria-selected={isSelected}
                aria-current={isSelected ? "true" : undefined}
                tabIndex={isSelected || (activeIndex === -1 && idx === 0) ? 0 : -1}
                onClick={() => onSelect(entry)}
              >
                <span className="pulls-rail-dot" data-state={state} aria-hidden="true" />
                <span className="pulls-rail-body">
                  <span className="pulls-rail-title">{pull.title}</span>
                  <span className="pulls-rail-meta">
                    <span className="pulls-rail-num">#{pull.number}</span>
                    {pull.author ? <span>· {pull.author}</span> : null}
                    {pull.updated_at ? <span className="pulls-rail-age">{compactAge(pull.updated_at)}</span> : null}
                    {checks ? <span className="pulls-rail-check" data-tone={checks} aria-hidden="true" /> : null}
                  </span>
                </span>
              </li>
            );
          })
        )}
      </ul>
    </aside>
  );
}
