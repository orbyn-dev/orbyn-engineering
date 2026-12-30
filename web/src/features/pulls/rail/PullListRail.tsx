import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent, type RefObject } from "react";
import { Check, Clock, MoreHorizontal, RefreshCw, X } from "lucide-react";
import { navigate } from "../../../product/state/route";
import { Menu } from "../../../ui/Menu";
import { IconButton } from "../../../ui/controls";
import { compactAge } from "../../../lib/format";
import { SearchPill } from "../../../ui/native";
import { tabKeys } from "../../../ui/tabKeys";
import { detailsKey, type PullFilters, type PullRowEntry } from "../model/pullModel";

export interface PullListRailProps {
  rows: readonly PullRowEntry[];
  selected: { project: string; number: number; repo?: string } | null;
  needle?: string;
  onNeedle?(value: string): void;
  onRefresh?(): void;
  refreshing?: boolean;
  onTable?(): void;
  filters: PullFilters;
  onFilters(next: PullFilters): void;
  openCount: number | null;
  draftCount: number | null;
  countsUnavailable?: boolean;
  loading: boolean;
  emptyLabel?: string;
  onRetry?(): void;
  moreOptionsRef?: RefObject<HTMLButtonElement | null>;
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

function checksStatusLabel(tone: "pass" | "fail" | "pending", pull: PullRowEntry["pull"]): string {
  if (tone === "fail") {
    const n = pull.checks?.failing ?? 0;
    return n === 1 ? "1 check failing" : n > 1 ? `${n} checks failing` : "Checks failing";
  }
  if (tone === "pending") {
    const n = pull.checks?.running ?? 0;
    return n === 1 ? "1 check running" : n > 1 ? `${n} checks running` : "Checks running";
  }
  const n = pull.checks?.passing ?? 0;
  return n === 1 ? "1 check passing" : n > 1 ? `${n} checks passing` : "Checks passing";
}

export function matchesRail({ pull, project_id, repo_name }: PullRowEntry, needle: string, projectName: (id: string) => string) {
  return [`#${pull.number}`, pull.title, pull.author, pull.head, repo_name, projectName(project_id)].join(" ").toLowerCase().includes(needle.trim().toLowerCase());
}

function focusElement(target: HTMLElement) {
  if (target.closest("[hidden]")) return;
  target.focus({ preventScroll: true });
  if (document.activeElement === target && !target.hasAttribute("data-focus-kept")) {
    target.setAttribute("data-focus-kept", "true");
    target.addEventListener("blur", () => target.removeAttribute("data-focus-kept"), { once: true });
  }
}

export function PullListRail({
  needle: controlled, onNeedle, onTable, onRefresh, refreshing,
  rows,
  selected,
  filters,
  onFilters,
  openCount,
  draftCount,
  countsUnavailable = false,
  loading,
  emptyLabel = "No matching pull requests",
  onRetry,
  moreOptionsRef,
  projectName,
  onSelect,
}: PullListRailProps) {
  const [local, setLocal] = useState("");
  const needle = controlled ?? local;
  const [menu, setMenu] = useState<{ x: number; y: number; trigger: HTMLElement } | null>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const sectionTabRef = useRef<HTMLButtonElement>(null);
  const retryBtnRef = useRef<HTMLButtonElement>(null);
  const pendingRetryFocus = useRef<{ trigger: HTMLElement; seenLoading: boolean } | null>(null);

  useEffect(() => {
    const onFocusIn = (event: FocusEvent) => {
      const pending = pendingRetryFocus.current;
      if (!pending) return;
      const target = event.target;
      if (
        target instanceof Element &&
        target !== document.body &&
        target !== document.documentElement &&
        target !== pending.trigger &&
        !pending.trigger.contains(target) &&
        target !== retryBtnRef.current
      ) {
        pendingRetryFocus.current = null;
      }
    };
    document.addEventListener("focusin", onFocusIn);
    return () => document.removeEventListener("focusin", onFocusIn);
  }, []);

  const visible = useMemo(() => {
    return rows.filter((entry) => matchesRail(entry, needle, projectName));
  }, [rows, needle, projectName]);

  const scopeKey = `${filters.project ?? ""}\0${filters.draft}\0${filters.states.join(",")}\0${needle}`;
  const prevScopeRef = useRef(scopeKey);
  useLayoutEffect(() => {
    if (prevScopeRef.current !== scopeKey) {
      prevScopeRef.current = scopeKey;
      pendingRetryFocus.current = null;
    }
  }, [scopeKey]);

  useLayoutEffect(() => {
    const pending = pendingRetryFocus.current;
    if (!pending) return;

    const active = document.activeElement;
    if (
      active &&
      active !== document.body &&
      active !== document.documentElement &&
      active.isConnected &&
      active !== pending.trigger &&
      active !== retryBtnRef.current
    ) {
      pendingRetryFocus.current = null;
      return;
    }

    if (loading || refreshing) {
      pending.seenLoading = true;
      return;
    }

    const triggerGone = !pending.trigger.isConnected;
    if (!pending.seenLoading && !triggerGone) return;

    pendingRetryFocus.current = null;
    if (!triggerGone) {
      if (active !== pending.trigger) focusElement(pending.trigger);
      return;
    }

    const target =
      retryBtnRef.current ??
      listRef.current?.querySelector<HTMLElement>("[role='option'][aria-selected='true']") ??
      listRef.current?.querySelector<HTMLElement>("[role='option']") ??
      sectionTabRef.current;
    if (target) focusElement(target);
  }, [onRetry, loading, refreshing, visible.length, selected?.project, selected?.number, selected?.repo]);

  const handleRetryClick = (event: MouseEvent<HTMLButtonElement>) => {
    const trigger = event.currentTarget;
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement || active === trigger || trigger.contains(active)) {
      pendingRetryFocus.current = { trigger, seenLoading: loading || Boolean(refreshing) };
    } else {
      pendingRetryFocus.current = null;
    }
    onRetry?.();
  };

  const handleRetryBlur = () => {
    const pending = pendingRetryFocus.current;
    if (!pending) return;
    queueMicrotask(() => {
      if (pendingRetryFocus.current !== pending) return;
      const active = document.activeElement;
      if (pending.trigger.isConnected && active !== pending.trigger && active !== retryBtnRef.current) {
        pendingRetryFocus.current = null;
      }
    });
  };

  const activeIndex = visible.findIndex(
    (entry) =>
      entry.project_id === selected?.project &&
      entry.pull.number === selected.number &&
      (entry.repo_id ?? undefined) === selected.repo,
  );

  const isStateActive = (id: (typeof RAIL_STATES)[number]["id"]) => {
    if (id === "open") return filters.states.length === 1 && filters.states[0] === "open" && filters.draft === "all";
    if (id === "draft") return filters.states.length === 1 && filters.states[0] === "open" && filters.draft === "only";
    return filters.states.length === 1 && filters.states[0] === id && filters.draft === "all";
  };

  const applyState = (id: (typeof RAIL_STATES)[number]["id"]) => {
    pendingRetryFocus.current = null;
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
    } else if ((event.key === "Enter" || event.key === " ") && focusedIndex >= 0) {
      event.preventDefault();
      const entry = visible[focusedIndex];
      if (entry) onSelect(entry);
    }
  };

  return (
    <aside className="pulls-rail" role="region" aria-label="Pull requests list">
      <div className="pulls-rail-head">
        <div
          className="pulls-rail-sections"
          role="tablist"
          aria-label="Reviews sections"
          onKeyDown={(event) => tabKeys(event, (index) => { if (index === 1) navigate({ name: "pulls", tab: "gate" }); })}
        >
          <button ref={sectionTabRef} type="button" role="tab" aria-selected={true} tabIndex={0} className="pulls-rail-section-tab">
            Pull requests
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={false}
            tabIndex={-1}
            className="pulls-rail-section-tab"
            onClick={() => navigate({ name: "pulls", tab: "gate" })}
          >
            Review gate
          </button>
        </div>
        <div className="pulls-rail-tools">
        <SearchPill
          value={needle}
          onChange={onNeedle ?? setLocal}
          placeholder="Filter…"
          ariaLabel="Filter pull requests"
          className="pulls-rail-search"
        />
        {onRefresh && <IconButton label="Refresh reviews" aria-busy={refreshing || loading} onClick={() => { pendingRetryFocus.current = null; onRefresh(); }}><RefreshCw size={14} aria-hidden /></IconButton>}
        {onTable && <IconButton ref={moreOptionsRef} label="More review options" aria-haspopup="menu" aria-expanded={!!menu} onClick={(event) => {
          const rect = event.currentTarget.getBoundingClientRect();
          setMenu({ x: rect.left, y: rect.bottom + 4, trigger: event.currentTarget });
        }}><MoreHorizontal size={14} aria-hidden /></IconButton>}
        {menu && onTable && <Menu x={menu.x} y={menu.y} trigger={menu.trigger} label="Review options" items={[{ label: "Table view", onSelect: onTable }]} onClose={() => setMenu(null)} />}
        </div>
        <div className="pulls-rail-filters" role="group" aria-label="Pull request state">
          {RAIL_STATES.map((item) => {
            const isCounted = item.id === "open" || item.id === "draft";
            const count = item.id === "open" ? openCount : item.id === "draft" ? draftCount : null;
            const showUnavailable = isCounted && countsUnavailable && count === null && !loading;
            return (
              <button
                key={item.id}
                type="button"
                className="pulls-rail-pill"
                aria-label={showUnavailable ? `${item.label}, count unavailable` : undefined}
                aria-pressed={isStateActive(item.id)}
                onClick={() => applyState(item.id)}
              >
                {item.label}
                {count !== null && !loading ? <span className="pulls-rail-pill-count">{count}</span> : null}
                {showUnavailable ? <span className="pulls-rail-pill-count" aria-hidden="true">{"\u2014"}</span> : null}
              </button>
            );
          })}
        </div>
      </div>
      {onRetry && <div className="pulls-rail-empty" role="alert">
        Couldn’t load pull requests. <button ref={retryBtnRef} type="button" className="btn btn-small" onClick={handleRetryClick} onBlur={handleRetryBlur}>Retry</button>
      </div>}
      <ul
        ref={listRef} data-queue
        className="pulls-rail-list"
        role="listbox"
        aria-label="Pull requests"
        onKeyDown={onListKeyDown}
      >
        {visible.length === 0 && !onRetry ? (
          <li className="pulls-rail-empty" role="presentation">
            {loading ? "Loading pull requests…" : needle.trim() ? "No matching pull requests" : emptyLabel}
          </li>
        ) : (
          visible.map((entry, idx) => {
            const { project_id, repo_id, pull } = entry;
            const key = detailsKey(project_id, pull.number, repo_id);
            const isSelected =
              project_id === selected?.project &&
              pull.number === selected.number &&
              (repo_id ?? undefined) === selected.repo;
            const state = statusKind(pull);
            const checks = checksTone(pull);
            const checksLabel = checks ? checksStatusLabel(checks, pull) : null;
            const place = (entry.repo_name ?? projectName(project_id))?.trim();
            const metaParts = [place, pull.author?.trim()].filter(Boolean);
            return (
              <li
                key={key}
                role="option"
                data-focus-kept="" data-queue-key={key}
                className="pulls-rail-item"
                aria-selected={isSelected}
                aria-current={isSelected ? "true" : undefined}
                tabIndex={isSelected || (activeIndex === -1 && idx === 0) ? 0 : -1}
                onClick={() => onSelect(entry)}
              >
                <span className="pulls-rail-dot" data-state={state} aria-hidden="true" />
                <span className="pulls-rail-body">
                  <span className="pulls-rail-title-row">
                    <span className="pulls-rail-title">{pull.title}</span>
                    {state === "draft" ? <span className="pulls-rail-draft">Draft</span> : null}
                  </span>
                  <span className="pulls-rail-meta">
                    <span className="pulls-rail-num">#{pull.number}</span>
                    {metaParts.map((part, index) => <span key={index}>· {part}</span>)}
                    {pull.updated_at ? <span className="pulls-rail-age">{compactAge(pull.updated_at)}</span> : null}
                    {checks && checksLabel ? (
                      <span className="pulls-rail-check" data-tone={checks} title={checksLabel}>
                        {checks === "fail" ? (
                          <X size={12} strokeWidth={2.4} aria-hidden="true" />
                        ) : checks === "pending" ? (
                          <Clock size={12} strokeWidth={2.2} aria-hidden="true" />
                        ) : (
                          <Check size={12} strokeWidth={2.4} aria-hidden="true" />
                        )}
                        <span className="sr-only">{checksLabel}</span>
                      </span>
                    ) : null}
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
