import { ArrowUpDown, Bookmark, Check, ChevronDown, ListFilter, Search, X } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode, type FormEvent } from "react";
import { navigate } from "../../../product/state/route";
import { Button, IconButton } from "../../../ui/controls";
import { ToolbarPopover } from "../../pulls";
import { TRACKER_NAMES, type IssueQuery, type TrackerKind, type TrackerRow } from "../contract";
import { Menu } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { useSortOffered } from "../api";
import { useViews, ViewsPanel, viewsLabel } from "./IssueViews";
import { activeChips, parseSearch, shownLine, sortWord, TRACKER_BADGES } from "../model/model";

const STATES = [["open", "Open"], ["closed", "Closed"], ["all", "All"]] as const;
const ASSIGNEES = [["any", "Anyone"], ["me", "Assigned to me"], ["none", "Unassigned"]] as const;

export interface ToolbarProps {
  compact?: boolean;
  actions?: ReactNode;
  query: IssueQuery;
  onQuery(next: IssueQuery): void;
  trackers: TrackerRow[];
  counts: { open: number; closed: number } | null;
  labels: { name: string; count: number }[];
  shown: number | null;
  phone: boolean;
}

const countText = (value: number | undefined) => (value === undefined ? "–" : String(value));

function TrackerGroup({ query, trackers, onPick, dismiss }: { query: IssueQuery; trackers: TrackerRow[]; onPick(tracker: TrackerKind | null): void; dismiss?(): void }) {
  const connected = trackers.filter((row) => row.connected).length;
  return (
    <div className="iss-pop-list" role="group" aria-label="Tracker">
      <button type="button" className="iss-pick" aria-pressed={query.tracker === null} onClick={() => { onPick(null); dismiss?.(); }}>
        <span className="iss-badge" aria-hidden>All</span>
        <span className="iss-pick-name">
          <b>All trackers</b>{" "}
          <span className="iss-pick-meta"><span className="iss-pick-status">{connected} connected</span></span>
        </span>
        {query.tracker === null ? <Check size={14} aria-hidden /> : null}
      </button>
      {trackers.map((row) => (
        <div key={row.tracker} className="iss-pick-row">
          <button type="button" className="iss-pick" aria-pressed={query.tracker === row.tracker} onClick={() => { onPick(row.tracker); dismiss?.(); }}>
            <span className="iss-badge" aria-hidden>{TRACKER_BADGES[row.tracker]}</span>
            <span className="iss-pick-name">
              <b>{TRACKER_NAMES[row.tracker]}</b>{" "}
              <span className="iss-pick-meta">
                {row.connected ? (
                  <>
                    {row.scope ? (
                      <>
                        <span className="iss-pick-scope">{row.scope}</span>{" "}
                        <span className="iss-pick-sep" aria-hidden="true">·</span>{" "}
                      </>
                    ) : null}
                    <span className="iss-pick-status">Connected</span>
                  </>
                ) : (
                  <span className="iss-pick-status">Not connected</span>
                )}
              </span>
            </span>
            {query.tracker === row.tracker ? <Check size={14} aria-hidden /> : null}
          </button>
          {row.connected ? null : (
            <Button small aria-label={`Connect ${TRACKER_NAMES[row.tracker]}`} onClick={() => { navigate({ name: "settings", section: "source-control", tab: "forges" }); dismiss?.(); }}>Connect</Button>
          )}
        </div>
      ))}
      <button type="button" className="iss-pop-foot" onClick={() => navigate({ name: "settings", section: "source-control", tab: "forges" })}>Manage trackers in Settings</button>
    </div>
  );
}

/** State lives in the tabs. On a phone the tracker joins them in the one sheet. */
function FilterPanel({ query, trackers, labels, phone, onApply, dismiss }: { query: IssueQuery; trackers: TrackerRow[]; labels: ToolbarProps["labels"]; phone: boolean; onApply(next: IssueQuery): void; dismiss(): void }) {
  const [draft, setDraft] = useState(query);
  const toggle = (name: string) => setDraft({ ...draft, labels: draft.labels.includes(name) ? draft.labels.filter((one) => one !== name) : [...draft.labels, name] });
  const known = [...new Set([...labels.map((label) => label.name), ...draft.labels])];
  return (
    <form className="iss-panel" onSubmit={(event: FormEvent) => { event.preventDefault(); onApply(draft); dismiss(); }}>
      {phone ? <TrackerGroup query={draft} trackers={trackers} onPick={(tracker) => setDraft({ ...draft, tracker })} /> : null}
      <div role="group" aria-label="Labels" className="iss-group">
        <b>Labels</b>
        {known.length === 0 ? <span className="iss-quiet">No labels in this list</span> : known.map((name) => (
          <label key={name}>
            <input type="checkbox" checked={draft.labels.includes(name)} onChange={() => toggle(name)} />
            {name}
            <span className="iss-quiet">{labels.find((label) => label.name === name)?.count ?? ""}</span>
          </label>
        ))}
      </div>
      <div role="group" aria-label="Assignee" className="iss-group">
        <b>Assignee</b>
        {ASSIGNEES.map(([id, word]) => (
          <label key={id}><input type="radio" name="iss-assignee" checked={draft.assignee === id} onChange={() => setDraft({ ...draft, assignee: id })} />{word}</label>
        ))}
      </div>
      <div className="iss-panel-foot">
        <Button small tone="quiet" onClick={() => setDraft({ ...draft, labels: [], assignee: "any" })}>Clear</Button>
        <Button small tone="primary" type="submit">Apply</Button>
      </div>
    </form>
  );
}

export function IssuesToolbar(props: ToolbarProps) {
  const { query, onQuery, trackers, counts, phone } = props;
  const [menu, setMenu] = useState<{ kind: "tracker" | "filters" | "views"; anchor: HTMLElement } | null>(null);
  const [text, setText] = useState(query.text);
  const sortLive = useSortOffered();
  const views = useViews();
  // The view the list was last set from, by name: it is only a name, so a view deleted elsewhere simply stops being applied.
  const [applied, setApplied] = useState<string | null>(null);
  const [sortMenu, setSortMenu] = useState<{ x: number; y: number } | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const chips = activeChips(query);
  const filterCount = query.labels.length + (query.assignee === "any" ? 0 : 1);
  const toggle = (kind: "tracker" | "filters" | "views", anchor: HTMLElement) => {
    views.refresh();
    setMenu(menu?.kind === kind ? null : { kind, anchor });
  };
  const current = views.views.find((view) => view.name === applied) ?? null;
  const shownView = viewsLabel(current, query, sortLive);
  const applyView = (next: IssueQuery) => { setText(next.text); onQuery(next); };
  const viewsPanel = (dismiss: () => void) => (
    <ViewsPanel query={query} sortOffered={sortLive} store={views} applied={applied} onApplied={setApplied} onApply={applyView} dismiss={dismiss} />
  );
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const parsed = parseSearch(text);
    setText(parsed.text);
    onQuery({ ...query, text: parsed.text, labels: [...new Set([...query.labels, ...parsed.labels])] });
  };
  // Filter the desktop queue as people type. Only Enter commits structured label syntax.
  useEffect(() => {
    if (!props.compact || text === query.text || /(?:^|\s)label:/i.test(text)) return;
    const timer = window.setTimeout(() => onQuery({ ...query, text }), 250);
    return () => window.clearTimeout(timer);
  }, [props.compact, query, text, onQuery]);
  const remove = (id: string) => {
    if (id === "text") { setText(""); onQuery({ ...query, text: "" }); }
    else if (id === "assignee") onQuery({ ...query, assignee: "any" });
    else onQuery({ ...query, labels: query.labels.filter((label) => `label:${label}` !== id) });
  };
  const clear = () => onQuery({ ...query, labels: [], assignee: "any" });
  const trackerLabel = query.tracker === null ? "All trackers" : TRACKER_NAMES[query.tracker];
  const sheet = phone && menu?.kind === "filters";
  return (
    <div className="iss-toolbar">
      <div className="iss-tabs" role="group" aria-label="State">
        {STATES.map(([id, word]) => (
          <button key={id} type="button" aria-pressed={query.state === id} onClick={() => onQuery({ ...query, state: id })}>
            {id === "all" ? word : <>{word} <span className="iss-tab-count">{countText(counts?.[id])}</span></>}
          </button>
        ))}
      </div>
      <form className="iss-search" role="search" onSubmit={submit}>
        <Search size={14} aria-hidden />
        <input ref={input} type="search" aria-label="Search issues" placeholder={props.compact ? "Filter…" : "Search, or label:bug"} value={text} onChange={(event) => setText(event.target.value)} />
        {phone || props.compact ? null : <kbd aria-hidden>/</kbd>}
      </form>
      <div className="iss-ctls">
        {phone ? <span className="iss-quiet">{trackerLabel}</span> : (
          <button type="button" className="iss-ctl" aria-haspopup="dialog" aria-expanded={menu?.kind === "tracker"} aria-label={`Tracker: ${trackerLabel}`} onClick={(event) => toggle("tracker", event.currentTarget)}>
            {!props.compact && query.tracker ? <span className="iss-badge" aria-hidden>{TRACKER_BADGES[query.tracker]}</span> : null}{trackerLabel}<ChevronDown size={12} aria-hidden />
          </button>
        )}
        <button type="button" className="iss-ctl" aria-haspopup="dialog" aria-expanded={menu?.kind === "filters"} onClick={(event) => toggle("filters", event.currentTarget)}>
          <ListFilter size={14} aria-hidden />{filterCount > 0 ? `Filters · ${filterCount}` : "Filters"}
        </button>
        {phone || !sortLive ? null : (
          // Live only once the service has said it offers the writes and the sort (`useSortOffered`); the choice is the query's `sort`.
          <>
            <button
              type="button"
              className="iss-ctl"
              aria-haspopup="menu"
              aria-expanded={sortMenu !== null}
              title={`Sort: ${sortWord(query.sort)}`} aria-label={`Sort: ${sortWord(query.sort)}`}
              onClick={(event) => {
                const rect = event.currentTarget.getBoundingClientRect();
                setSortMenu(sortMenu ? null : { x: rect.left, y: rect.bottom + 4 });
              }}
            >
              {props.compact ? <ArrowUpDown size={14} aria-hidden /> : <>Sort: {sortWord(query.sort)}<ChevronDown size={12} aria-hidden /></>}
            </button>
            <Presence>
              {sortMenu ? (
                <Menu
                  x={sortMenu.x}
                  y={sortMenu.y}
                  label="Sort issues"
                  minWidth={160}
                  onClose={() => setSortMenu(null)}
                  items={(["updated", "created"] as const).map((id) => ({
                    label: sortWord(id),
                    selected: (query.sort ?? "updated") === id,
                    leadCheck: true,
                    onSelect: () => { if ((query.sort ?? "updated") !== id) onQuery({ ...query, sort: id }); },
                  }))}
                />
              ) : null}
            </Presence>
          </>
        )}
        {phone ? null : (
          <button type="button" className="iss-ctl" aria-haspopup="dialog" aria-expanded={menu?.kind === "views"} title={shownView.name} aria-label={current ? `Views: ${shownView.name}${shownView.edited ? ", edited" : ""}` : "Views"} onClick={(event) => toggle("views", event.currentTarget)}>
            {props.compact ? <Bookmark size={14} aria-hidden /> : <><span className="iss-view-name">{shownView.name}</span>{shownView.edited ? <span className="iss-view-edited">· edited</span> : null}<ChevronDown size={12} aria-hidden /></>}
          </button>
        )}
        {props.actions}
      </div>
      {chips.length > 0 ? (
        <div className="iss-chips">
          {chips.map((chip) => (
            <span key={chip.id} className="iss-chip">{chip.label}<button type="button" aria-label={`Remove ${chip.label}`} onClick={() => remove(chip.id)}><X size={11} aria-hidden /></button></span>
          ))}
          {props.shown !== null && counts ? <span className="iss-count" role="status">{shownLine(props.shown, counts, query.state)}</span> : null}
          {filterCount > 0 ? <button type="button" className="iss-clear" onClick={clear}>Clear filters</button> : null}
          {query.text ? <button type="button" className="iss-clear" onClick={() => remove("text")}>Clear search</button> : null}
        </div>
      ) : null}
      {menu ? (
        <ToolbarPopover anchor={menu.anchor} align={menu.kind === "tracker" ? "start" : "end"} label={menu.kind === "tracker" ? "Tracker" : menu.kind === "views" ? "Views" : "Filters"} layout={sheet ? "sheet" : "popover"} width={menu.kind === "tracker" ? 320 : menu.kind === "views" ? 320 : 280} onClose={() => setMenu(null)}>
          {(dismiss) =>
            menu.kind === "tracker" ? (
              <TrackerGroup query={query} trackers={trackers} onPick={(tracker) => onQuery({ ...query, tracker })} dismiss={dismiss} />
            ) : menu.kind === "views" ? (
              viewsPanel(dismiss)
            ) : sheet ? (
              <>
                <div className="pulls-sheet-top" data-sheet-handle>
                  <span className="pulls-grab" aria-hidden />
                  <div className="pulls-sheet-head"><b>Filters</b><IconButton label="Close" onClick={dismiss}><X size={14} aria-hidden /></IconButton></div>
                </div>
                <div className="pulls-sheet-body">{viewsPanel(dismiss)}<FilterPanel query={query} trackers={trackers} labels={props.labels} phone onApply={onQuery} dismiss={dismiss} /></div>
              </>
            ) : (
              <FilterPanel query={query} trackers={trackers} labels={props.labels} phone={false} onApply={onQuery} dismiss={dismiss} />
            )
          }
        </ToolbarPopover>
      ) : null}
    </div>
  );
}
