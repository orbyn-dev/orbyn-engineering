import { Check, ChevronDown, Pause, Search, SlidersHorizontal, TriangleAlert, X } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ToolbarPopover } from "./ToolbarPopover";
import "../pullsToolbar.css";
import { activeChips, clearedFilters, pullData, takeLabels, sortName, type PullSort } from "../model/pullModel";
import type { ToolbarProps } from "./toolbarTypes";
import { Matched, SearchBox, revealToolbarTrigger, toggle, type Kind } from "./toolbarParts";
import { FilterFields } from "./FilterFields";

export function PullsToolbar(props: ToolbarProps) {
  const has = props.has ?? pullData;
  const { filters, onFilters, sort, onSort, text, onText, tokens, onTokens, onSubmit } = props;
  const [menu, setMenu] = useState<{ kind: Kind; anchor: HTMLElement; sheet: boolean } | null>(null);
  const [repoFind, setRepoFind] = useState("");
  const field = useRef<HTMLInputElement>(null);
  const pillsRef = useRef<HTMLDivElement>(null);
  const selsRef = useRef<HTMLDivElement>(null);
  const filtersTriggerRef = useRef<HTMLButtonElement>(null);
  const pendingClearFocus = useRef<{ origin: Element | null } | null>(null);
  const chips = useMemo(() => activeChips(filters), [filters]);
  useLayoutEffect(() => {
    const pending = pendingClearFocus.current;
    if (!pending || chips.length > 0) return;
    pendingClearFocus.current = null;
    const active = document.activeElement;
    const focusLost = !active || active === document.body || active === document.documentElement || !active.isConnected;
    if (!focusLost && active !== pending.origin) return;
    filtersTriggerRef.current?.focus({ preventScroll: true });
  }, [chips.length]);
  const sortMenuId = useId();
  const sortByHeadingId = `${sortMenuId}-sort-by`;
  const sortDirHeadingId = `${sortMenuId}-sort-dir`;
  const sortLabel = `Sort: ${sortName(sort)}`;
  const count = chips.length;
  const filtersLabel = count > 0 ? `Filters · ${count}` : "Filters";
  const project = props.projects.find((entry) => entry.id === filters.project);
  const projectLabel = project ? project.name : "All projects";
  const repos = props.repositories ?? [];
  const showRepoControl = project !== undefined && repos.length > 1;
  const selectedRepo = props.selectedRepo ?? null;
  const activeRepo = selectedRepo ? repos.find((entry) => entry.id === selectedRepo) : undefined;
  const repoLabel = activeRepo ? activeRepo.name : "All repositories";

  useLayoutEffect(() => {
    const active = document.activeElement;
    if (!(active instanceof HTMLElement)) return;
    if (selsRef.current?.contains(active)) revealToolbarTrigger(active, selsRef.current);
    else if (pillsRef.current?.contains(active)) revealToolbarTrigger(active, pillsRef.current);
  }, [sortLabel, filtersLabel, projectLabel, repoLabel, showRepoControl, props.loading, props.openCount, props.draftCount, menu]);
  const repoNeedle = repoFind.trim().toLowerCase();
  const visibleRepos = repoNeedle ? repos.filter((entry) => entry.name.toLowerCase().includes(repoNeedle)) : repos;

  // "/" jumps to the search from anywhere that isn't already a text field.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "/" || event.metaKey || event.ctrlKey || event.altKey) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, [contenteditable='true'], [role='dialog']")) return;
      event.preventDefault();
      field.current?.focus();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  const commitTokens = (value: string, final: boolean, submit = false) => {
    const taken = takeLabels(value, final);
    if (taken.labels.length > 0) {
      const merged = [...new Set([...tokens, ...taken.labels])];
      if (merged.length !== tokens.length) onTokens(merged);
    }
    onText(taken.labels.length > 0 || final ? taken.rest : value);
    if (submit) onSubmit(taken.rest);
  };
  const clearSearch = () => {
    onText("");
    onTokens([]);
    onSubmit("");
  };
  const open = (kind: Kind) => (event: React.MouseEvent<HTMLElement>) => {
    const anchor = event.currentTarget;
    revealToolbarTrigger(anchor, selsRef.current);
    if (menu?.kind !== kind && kind === "repository") setRepoFind("");
    setMenu(menu?.kind === kind ? null : { kind, anchor, sheet: props.phone && kind === "filters" });
  };
  const sheet = props.phone;

  const dots = project ? [project] : props.projects.slice(0, 3);
  const searchField = (
    <div className="pulls-fld" data-focus-scope>
      <div className="pulls-inp">
        <Search size={14} aria-hidden />
        {tokens.map((token) => (
          <span key={token} className="pulls-tok">
            label:{token}
            <button type="button" className="pulls-x" aria-label={`Remove label:${token}`} onClick={() => onTokens(tokens.filter((one) => one !== token))}>
              <X size={10} aria-hidden />
            </button>
          </span>
        ))}
        <input
          ref={field}
          aria-label="Search pull requests"
          placeholder={tokens.length > 0 ? "" : "Search, or label:bug"}
          value={text}
          onChange={(event) => {
            commitTokens(event.target.value, false);
          }}
          onBlur={() => commitTokens(text, true)}
          onKeyDown={(event) => {
            if (event.key === "Enter") commitTokens(text, true, true);
            else if (event.key === "Escape" && (text || tokens.length > 0)) {
              event.stopPropagation();
              clearSearch();
            } else if (event.key === "Backspace" && !text && tokens.length > 0) onTokens(tokens.slice(0, -1));
          }}
        />
        {text || tokens.length > 0 ? (
          <button type="button" className="pulls-x pulls-clear" aria-label="Clear search" onClick={() => { clearSearch(); field.current?.focus(); }}>
            <X size={12} aria-hidden />
          </button>
        ) : (
          <kbd aria-hidden>/</kbd>
        )}
      </div>
    </div>
  );

  return (
    <>
      <div className="pulls-tb">
        <div
          ref={pillsRef}
          className="pulls-tbp"
          role="group"
          aria-label="Quick filters"
          onFocus={(event) => {
            if (event.target instanceof HTMLElement) revealToolbarTrigger(event.target, event.currentTarget);
          }}
        >
          <button
            type="button"
            className="pulls-pill"
            aria-pressed={filters.states.length === 1 && filters.states[0] === "open" && filters.draft === "all"}
            onClick={() => onFilters({ ...filters, states: ["open"], draft: "all" })}
          >
            Open · {props.loading ? "\u2026" : props.unavailable ? "\u2013" : props.openCount}
          </button>
          <button
            type="button"
            className="pulls-pill"
            aria-pressed={filters.states.length === 1 && filters.states[0] === "open" && filters.draft === "only"}
            onClick={() => onFilters({ ...filters, states: ["open"], draft: "only" })}
          >
            Drafts · {props.loading ? "\u2026" : props.unavailable ? "\u2013" : props.draftCount}
          </button>
          {(["merged", "closed"] as const).map((state) => (
            <button
              key={state}
              type="button"
              className="pulls-pill"
              aria-pressed={filters.states.length === 1 && filters.states[0] === state && filters.draft === "all"}
              onClick={() => onFilters({ ...filters, states: [state], draft: "all" })}
            >
              {state === "merged" ? "Merged" : "Closed"}
            </button>
          ))}
        </div>
        <div className="pulls-tbr">
          <div className="pulls-searchrow">
            {searchField}
            {props.phoneRefresh}
          </div>
          <div
            ref={selsRef}
            className="pulls-sels"
            onFocus={(event) => {
              if (event.target instanceof HTMLElement) revealToolbarTrigger(event.target, event.currentTarget);
            }}
          >
            <button type="button" className="pulls-sel" aria-haspopup="menu" aria-expanded={menu?.kind === "project"} data-on={menu?.kind === "project" || undefined} title={project?.name} onClick={open("project")}>
              <span className="pulls-dots" aria-hidden>
                {dots.map((entry) => (
                  <i key={entry.id} className={`project-color-${entry.color}`} />
                ))}
              </span>
              <span className="pulls-sel-label">{projectLabel}</span>
              <ChevronDown size={14} aria-hidden />
            </button>
            {showRepoControl ? (
              <button
                type="button"
                className="pulls-sel"
                aria-haspopup="menu"
                aria-expanded={menu?.kind === "repository"}
                data-on={menu?.kind === "repository" || undefined}
                title={activeRepo?.name}
                onClick={open("repository")}
              >
                <span className="pulls-sel-label">{repoLabel}</span>
                <ChevronDown size={14} aria-hidden />
              </button>
            ) : null}
            <button ref={filtersTriggerRef} type="button" className="pulls-sel" aria-haspopup="dialog" aria-expanded={menu?.kind === "filters"} data-on={menu?.kind === "filters" || count > 0 || undefined} onClick={open("filters")}>
              <SlidersHorizontal size={14} aria-hidden />
              {filtersLabel}
            </button>
            <button type="button" className="pulls-sel" aria-haspopup="menu" aria-expanded={menu?.kind === "sort"} data-on={menu?.kind === "sort" || undefined} onClick={open("sort")}>
              {sortLabel}
              <ChevronDown size={14} aria-hidden />
            </button>
          </div>
        </div>
      </div>
      {has.viewerLogin ? (
        <div className="pull-personal" role="group" aria-label="Personal filters">
          {has.reviewRequests ? (
            <button type="button" className="pulls-pill" aria-pressed={filters.review.includes("review_required")}
              onClick={() => onFilters({ ...filters, review: toggle(filters.review, "review_required") })}>
              Review requested
            </button>
          ) : null}
          <button type="button" className="pulls-pill" aria-pressed={filters.me}
            onClick={() => onFilters({ ...filters, me: !filters.me, author: null })}>
            Authored by me
          </button>
        </div>
      ) : null}
      {chips.length > 0 ? (
        <div className="pulls-chiprow" role="group" aria-label="Active filters">
          {chips.map((chip) => {
            const dependent = props.detailsWait !== undefined && (chip.id === "review:review_required" || chip.id.startsWith("requested:"));
            const waiting = dependent && props.detailsWait === "waiting";
            const chipEl = (
              <span key={chip.id} className="pulls-fchip" data-wait={dependent ? props.detailsWait : undefined}>
                {dependent && props.detailsWait === "failed" ? <TriangleAlert size={14} className="pulls-chip-alert" aria-hidden /> : null}
                {dependent && props.detailsWait === "paused" ? <Pause size={14} className="pulls-chip-alert" aria-hidden /> : null}
                {chip.label}
                <button type="button" className="pulls-x" aria-label={`Remove filter ${chip.label}`} onClick={() => onFilters(chip.remove(filters))}>
                  {waiting ? <i className="pulls-wait spin" aria-hidden /> : <X size={10} aria-hidden />}
                </button>
              </span>
            );
            // A paused chip says why in the tooltip the rows use, not the browser's.
            return dependent && props.detailsWait === "paused" ? (
              <span key={chip.id} className="pulls-chipwrap-tip">
                {chipEl}
                <span role="tooltip" className="pull-tip">
                  Paused
                </span>
              </span>
            ) : (
              chipEl
            );
          })}
          <button
            type="button"
            className="pulls-ghost"
            onClick={(event) => {
              const button = event.currentTarget;
              const active = document.activeElement;
              if (active === button || (active && button.closest(".pulls-chiprow")?.contains(active))) {
                pendingClearFocus.current = { origin: active };
              }
              onFilters(clearedFilters(filters));
            }}
          >
            Clear all
          </button>
        </div>
      ) : null}
      {menu?.kind === "project" ? (
        <ToolbarPopover anchor={menu.anchor} triggerLabel={projectLabel} label="Project" role="menu" width={240} onClose={() => setMenu(null)}>
          {(dismiss) => (
            <>
              <div className="pulls-mh">Project</div>
              <button
                type="button"
                role="menuitemradio"
                aria-checked={filters.project === null}
                className="pulls-mi"
                onClick={() => {
                  onFilters({ ...filters, project: null });
                  dismiss();
                }}
              >
                <span className="pulls-lead">{filters.project === null ? <Check size={14} aria-hidden /> : null}</span>
                <i className="pulls-dot pulls-dot-hollow" aria-hidden />
                <span className="pulls-mi-label">All projects</span>
                <span className="pulls-k">{props.allCount}</span>
              </button>
              {props.projects.map((entry) => (
                <button
                  key={entry.id}
                  type="button"
                  role="menuitemradio"
                  aria-checked={filters.project === entry.id}
                  className="pulls-mi"
                  title={entry.name}
                  onClick={() => {
                    onFilters({ ...filters, project: entry.id });
                    dismiss();
                  }}
                >
                  <span className="pulls-lead">{filters.project === entry.id ? <Check size={14} aria-hidden /> : null}</span>
                  <i className={`pulls-dot project-color-${entry.color}`} aria-hidden />
                  <span className="pulls-mi-label">{entry.name}</span>
                  <span className="pulls-k">{entry.count}</span>
                </button>
              ))}
            </>
          )}
        </ToolbarPopover>
      ) : null}
      {menu?.kind === "repository" && showRepoControl ? (
        <ToolbarPopover
          anchor={menu.anchor}
          triggerLabel={repoLabel}
          label="Repository"
          role="menu"
          width={250}
          onClose={() => {
            setRepoFind("");
            setMenu(null);
          }}
        >
          {(dismiss) => (
            <>
              <div className="pulls-mh">Repository</div>
              {repos.length >= 7 ? (
                <div className="pulls-msub">
                  <SearchBox label="Search repositories" placeholder="Search repositories" value={repoFind} onChange={setRepoFind} />
                </div>
              ) : null}
              <button
                type="button"
                role="menuitemradio"
                aria-checked={selectedRepo === null}
                className="pulls-mi"
                onClick={() => {
                  props.onSelectRepo?.(null);
                  dismiss();
                }}
              >
                <span className="pulls-lead">{selectedRepo === null ? <Check size={14} aria-hidden /> : null}</span>
                <i className="pulls-dot pulls-dot-hollow" aria-hidden />
                <span className="pulls-mi-label">All repositories</span>
                {props.repoAllCount !== undefined ? <span className="pulls-k">{props.repoAllCount}</span> : null}
              </button>
              <div className={repos.length >= 7 ? "pulls-repo-scroll" : undefined}>
                {visibleRepos.map((entry) => (
                  <button
                    key={entry.id}
                    type="button"
                    role="menuitemradio"
                    aria-checked={selectedRepo === entry.id}
                    className="pulls-mi"
                    title={entry.name}
                    onClick={() => {
                      props.onSelectRepo?.(entry.id);
                      dismiss();
                    }}
                  >
                    <span className="pulls-lead">{selectedRepo === entry.id ? <Check size={14} aria-hidden /> : null}</span>
                    <i className={`pulls-dot project-color-${entry.color}`} aria-hidden />
                    <span className="pulls-mi-label">{repoNeedle ? <Matched name={entry.name} find={repoFind.trim()} /> : entry.name}</span>
                    {entry.error ? (
                      <span className="pulls-k pulls-repo-err">Could not read</span>
                    ) : entry.count !== undefined ? (
                      <span className="pulls-k" data-zero={entry.count === 0 || undefined}>
                        {entry.count}
                      </span>
                    ) : null}
                  </button>
                ))}
              </div>
            </>
          )}
        </ToolbarPopover>
      ) : null}
      {menu?.kind === "sort" ? (
        <ToolbarPopover anchor={menu.anchor} triggerLabel={sortLabel} label="Sort" role="menu" width={200} onClose={() => setMenu(null)}>
          {(dismiss) => (
            <>
              <div className="pulls-mc" role="group" aria-labelledby={sortByHeadingId}>
                <div id={sortByHeadingId} className="pulls-mh">Sort by</div>
                {(
                  [
                    { label: "Updated", on: sort.by === "updated", to: { by: "updated", dir: sort.dir }, shown: true },
                    { label: "Created", on: sort.by === "created" && sort.dir === "newest", to: { by: "created", dir: "newest" }, shown: props.oneRepo },
                    { label: "Most comments", on: sort.by === "comments", to: { by: "comments", dir: "newest" }, shown: has.commentCount },
                    { label: "Oldest", on: sort.by === "created" && sort.dir === "oldest", to: { by: "created", dir: "oldest" }, shown: props.oneRepo },
                  ] as { label: string; on: boolean; to: PullSort; shown: boolean }[]
                )
                  .filter((entry) => entry.shown)
                  .map((entry) => (
                    <button
                      key={entry.label}
                      type="button"
                      role="menuitemradio"
                      aria-checked={entry.on}
                      className="pulls-mi"
                      onClick={() => {
                        onSort(entry.to);
                        dismiss();
                      }}
                    >
                      <span className="pulls-lead">{entry.on ? <Check size={14} aria-hidden /> : null}</span>
                      {entry.label}
                    </button>
                  ))}
              </div>
              <hr className="pulls-msep" />
              <div className="pulls-mc" role="group" aria-labelledby={sortDirHeadingId}>
                <div id={sortDirHeadingId} className="pulls-mh">Direction</div>
                <div className="pulls-msub">
                  <div
                    className="segmented"
                    onKeyDown={(event) => {
                      if (event.altKey || event.ctrlKey || event.metaKey) return;
                      if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
                      const buttons = [
                        ...event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="menuitemradio"]:not(:disabled)'),
                      ];
                      const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
                      if (at < 0 || buttons.length === 0) return;
                      event.preventDefault();
                      event.stopPropagation();
                      const step = event.key === "ArrowRight" ? 1 : -1;
                      buttons[(at + step + buttons.length) % buttons.length]?.focus();
                    }}
                  >
                    {(
                      [
                        { dir: "newest", label: "Newest first" },
                        { dir: "oldest", label: "Oldest first" },
                      ] as const
                    ).map((entry) => (
                      <button
                        key={entry.dir}
                        type="button"
                        role="menuitemradio"
                        aria-checked={sort.dir === entry.dir}
                        onClick={() => onSort({ ...sort, dir: entry.dir })}
                      >
                        {entry.label}
                      </button>
                    ))}
                  </div>
                </div>
              </div>
            </>
          )}
        </ToolbarPopover>
      ) : null}
      {menu?.kind === "filters" ? (
        <ToolbarPopover
          anchor={menu.anchor}
          triggerLabel={filtersLabel}
          label="Filters"
          layout={menu.sheet ? "sheet" : "popover"}
          width={470}
          // Past the phone breakpoint the sheet closes the normal way; it never turns into the popover.
          closeNow={menu.sheet && !sheet}
          onClose={() => setMenu(null)}
        >
          {(dismiss) => <FilterFields props={props} count={count} sheet={menu.sheet} dismiss={dismiss} />}
        </ToolbarPopover>
      ) : null}
    </>
  );
}
