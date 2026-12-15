import { useMemo, useRef, useState, type KeyboardEvent } from "react";
import { compactAge } from "../../../lib/format";
import { useAsync } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { SearchPill } from "../../../ui/native";
import { issuesApi, useApiVersion } from "../api";
import type { IssueQuery, IssueSummary } from "../contract";
import { noQuery, refKey, trackerName } from "../model/model";
import { IssueGlyph } from "../list/IssueGlyph";

export interface IssueListRailProps {
  active: { tracker: string; scope: string; key: string };
  initialQuery?: IssueQuery;
  initialState?: IssueQuery["state"];
}

const RAIL_STATES = [
  { id: "open", label: "Open" },
  { id: "closed", label: "Closed" },
  { id: "all", label: "All" },
] as const;

export function IssueListRail({ active, initialQuery, initialState = initialQuery?.state ?? "open" }: IssueListRailProps) {
  const version = useApiVersion();
  const [state, setState] = useState<IssueQuery["state"]>(initialState);
  const [needle, setNeedle] = useState("");
  const listRef = useRef<HTMLUListElement>(null);

  const query = useMemo<IssueQuery>(() => ({ ...(initialQuery ?? noQuery), state }), [initialQuery, state]);
  const read = useAsync(`issues:rail:${version}:${JSON.stringify(query)}`, (signal) => issuesApi().list(query, signal));
  const issues = useMemo(() => read.data?.issues ?? [], [read.data]);
  const counts = read.data?.counts ?? null;

  const visible = useMemo(() => {
    const q = needle.trim().toLowerCase();
    if (!q) return issues;
    return issues.filter((issue) => {
      const hay = `${issue.display_key} ${issue.title} ${issue.author?.login ?? ""} ${trackerName(issue.tracker)} ${issue.labels.map((l) => l.name).join(" ")}`.toLowerCase();
      return hay.includes(q);
    });
  }, [issues, needle]);

  const activeKey = `${active.tracker}:${active.scope}:${active.key}`;
  const activeIndex = visible.findIndex((issue) => refKey(issue) === activeKey);

  const openIssue = (issue: IssueSummary) => {
    navigate({ name: "issues", tracker: issue.tracker, scope: issue.scope, key: issue.key });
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
      const issue = visible[focusedIndex];
      if (issue) openIssue(issue);
    }
  };

  return (
    <aside className="iss-rail" role="region" aria-label="Issues list">
      <div className="iss-rail-head">
        <SearchPill
          value={needle}
          onChange={setNeedle}
          placeholder="Filter issues…"
          ariaLabel="Filter issues"
          className="iss-rail-search"
        />
        <div className="iss-rail-filters" role="group" aria-label="Issue state">
          {RAIL_STATES.map((item) => {
            const count = item.id === "open" ? counts?.open : item.id === "closed" ? counts?.closed : undefined;
            return (
              <button
                key={item.id}
                type="button"
                className="iss-rail-pill"
                aria-pressed={state === item.id}
                onClick={() => setState(item.id)}
              >
                {item.label}
                {count !== undefined ? <span className="iss-rail-pill-count">{count}</span> : null}
              </button>
            );
          })}
        </div>
      </div>
      {read.status === "error" && <div className="iss-rail-empty" role="alert">
        Couldn’t load issues. <button type="button" className="btn btn-small" onClick={() => void read.reload()}>Retry</button>
      </div>}
      <ul
        ref={listRef}
        className="iss-rail-list"
        role="listbox"
        aria-label="Issues"
        onKeyDown={onListKeyDown}
      >
        {visible.length === 0 && read.status !== "error" ? (
          <li className="iss-rail-empty" role="presentation">
            {read.status === "loading" ? "Loading issues…" : "No matching issues"}
          </li>
        ) : (
          visible.map((issue, idx) => {
            const key = refKey(issue);
            const isSelected = key === activeKey;
            return (
              <li
                key={key}
                role="option"
                className="iss-rail-item"
                aria-selected={isSelected}
                aria-current={isSelected ? "true" : undefined}
                tabIndex={isSelected || (activeIndex === -1 && idx === 0) ? 0 : -1}
                onClick={() => openIssue(issue)}
              >
                <span className="iss-rail-glyph" aria-hidden="true">
                  <IssueGlyph state={issue.state} />
                </span>
                <span className="iss-rail-body">
                  <span className="iss-rail-title">{issue.title}</span>
                  <span className="iss-rail-meta">
                    <span className="iss-rail-key">{issue.display_key}</span>
                    <span>· {trackerName(issue.tracker)}</span>
                    {issue.author ? <span>· {issue.author.login}</span> : null}
                    <time className="iss-rail-age" dateTime={issue.updated_at}>
                      {compactAge(issue.updated_at)}
                    </time>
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
