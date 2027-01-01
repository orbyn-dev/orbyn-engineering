import { Plus, X } from "lucide-react";
import { useEffect, useRef, useState, type FormEvent } from "react";
import type { Thread } from "../../../api/types";
import { ApiFailure } from "../../../api/client";
import { toFailure } from "../../../lib/useAsync";
import { useLayoutWidth } from "../../../lib/useLayout";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { Button, IconButton } from "../../../ui/controls";
import { ToolbarPopover } from "../../pulls";
import { issuesApi, useTrackers } from "../api";
import { TRACKER_NAMES, type IssueRef } from "../contract";
import { IssueGlyph } from "../list/IssueGlyph";
import { moveListboxOption } from "./LinkIssueDialog";
import { useThreadIssues } from "../model/links";
import { notFoundWords, numberOf, refKey, stateWord } from "../model/model";

const LONG_PRESS_MS = 500;

function Row({ thread, issue, phone, onOpen, onUnlinked }: { thread: Thread; issue: IssueRef; phone: boolean; onOpen(): void; onUnlinked(): Promise<void> }) {
  const pushToast = useUi((state) => state.pushToast);
  const [armed, setArmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const unlink = async (from: HTMLButtonElement) => {
    if (busy) return;
    const row = from.closest(".iss-prow");
    const adjacent = row?.nextElementSibling?.querySelector<HTMLElement>(".iss-prow-open")
      ?? row?.previousElementSibling?.querySelector<HTMLElement>(".iss-prow-open");
    setBusy(true);
    try {
      await issuesApi().unlink(thread.id, issue);
      await onUnlinked();
      // A disabled or removed Unlink button loses focus. Respect any move made while the write was pending.
      if (document.activeElement === from || document.activeElement === document.body) adjacent?.focus();
    } catch (failure) {
      setBusy(false);
      pushToast(`Couldn't do that. ${toFailure(failure).message}`);
    }
  };
  return (
    <div className="iss-prow" data-armed={armed || undefined}>
      <button
        type="button"
        className="iss-prow-open"
        aria-label={`${issue.display_key} ${issue.title}`}
        // On a phone, press and hold a row to reach Unlink.
        onPointerDown={phone ? () => { timer.current = setTimeout(() => setArmed(true), LONG_PRESS_MS); } : undefined}
        onPointerUp={phone ? () => clearTimeout(timer.current) : undefined}
        onPointerLeave={phone ? () => clearTimeout(timer.current) : undefined}
        onContextMenu={phone ? (event) => { event.preventDefault(); setArmed(true); } : undefined}
        onClick={() => { onOpen(); navigate({ name: "issues", tracker: issue.tracker, scope: issue.scope, key: issue.key }); }}
      >
        <span className="iss-prow-title"><span className="iss-key">{issue.display_key}</span><b>{issue.title}</b></span>
        <span className="iss-prow-meta">
          <span className="iss-state"><IssueGlyph state={issue.state} size={12} />{stateWord(issue.state)}</span>
          <span>{TRACKER_NAMES[issue.tracker]}</span>
          {issue.labels.slice(0, 3).map((label, at) => <span key={`${at}:${label.name}`} className="iss-label">{label.name}</span>)}
        </span>
      </button>
      <button type="button" className="iss-unlink" aria-label={`Unlink ${issue.display_key}`} disabled={busy} onClick={(event) => void unlink(event.currentTarget)}>Unlink</button>
    </div>
  );
}

/**
 * Link an issue: a number, words or a pasted issue link. Matches are searched in the connected trackers and chosen from the list;
 * nothing is linked until Link is pressed, once. A number that is no issue says so under the field and links nothing.
 */
export function LinkForm({ thread, onDone, onCancel }: { thread: Thread; onDone(): void; onCancel(): void }) {
  const { reload } = useThreadIssues(thread.id);
  const { rows } = useTrackers();
  const [value, setValue] = useState("");
  const [options, setOptions] = useState<IssueRef[]>([]);
  const [chosen, setChosen] = useState<IssueRef | null>(null);
  const [activeIndex, setActiveIndex] = useState(-1);
  const [error, setError] = useState<string | null>(null);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const list = useRef<HTMLUListElement>(null);
  // Search as the person types, after a short pause, and ignore an answer that a newer search has passed.
  const latest = useRef(0);
  useEffect(() => {
    const text = value.trim();
    const id = ++latest.current;
    setSearchError(null);
    setActiveIndex(-1);
    if (!text) { setOptions([]); return; }
    const timer = setTimeout(() => {
      issuesApi().find(text).then(
        (found) => {
          if (id === latest.current) {
            setOptions(found);
            setActiveIndex(-1);
            setSearchError(null);
          }
        },
        (failure: unknown) => {
          if (id === latest.current) {
            setOptions([]);
            setActiveIndex(-1);
            setSearchError(toFailure(failure).message);
          }
        },
      );
    }, 150);
    return () => clearTimeout(timer);
  }, [value]);
  const active = activeIndex >= 0 && activeIndex < options.length ? activeIndex : -1;
  const selectOption = (option: IssueRef) => {
    setChosen(option);
    setValue(`${option.display_key} ${option.title}`);
    setOptions([option]);
    setActiveIndex(-1);
    setError(null);
  };
  const first = rows?.find((row) => row.connected) ?? null;
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setError(null);
    let target = chosen;
    if (!target) {
      if (searchError) { setError(searchError); return; }
      const text = value.trim();
      const exact = options.filter((option) => numberOf(text) !== null ? option.key === numberOf(text) : option.display_key.toLowerCase() === text.toLowerCase());
      if (exact.length === 1) target = exact[0]!;
      else if (options.length > 1 || exact.length > 1) { setError("Choose one of the issues listed."); return; }
      else {
        const shown = numberOf(text) !== null ? `#${numberOf(text)}` : text;
        setError(first ? notFoundWords(shown, { scope: first.scope ?? "", tracker: first.tracker }) : "No tracker is connected.");
        return;
      }
    }
    setBusy(true);
    try {
      await issuesApi().link(thread.id, target);
      await reload();
      onDone();
    } catch (failure) {
      setBusy(false);
      setError(failure instanceof ApiFailure && failure.status === 404 ? notFoundWords(target.display_key, target) : toFailure(failure).message);
    }
  };
  return (
    <form className="iss-link" onSubmit={(event) => void submit(event)}>
      <div className="iss-pop-head">Link an issue</div>
      <label className="iss-link-label">
        <span>Issue number or link</span>
        <input
          role="combobox"
          aria-label="Issue number or link"
          aria-expanded={options.length > 0}
          aria-controls="iss-link-options"
          aria-autocomplete="list"
          aria-activedescendant={active >= 0 ? `iss-link-option-${active}` : undefined}
          autoFocus
          value={value}
          data-invalid={error || searchError ? "" : undefined}
          onChange={(event) => { setValue(event.target.value); setChosen(null); setActiveIndex(-1); setError(null); setSearchError(null); }}
          onKeyDown={(event) => {
            if (options.length === 0) return;
            if (event.key === "ArrowDown") { event.preventDefault(); setActiveIndex((i) => Math.min(options.length - 1, i + 1)); }
            else if (event.key === "ArrowUp") { event.preventDefault(); setActiveIndex((i) => (i <= 0 ? 0 : i - 1)); }
            else if (event.key === "Enter" && active >= 0 && options[active]) { event.preventDefault(); selectOption(options[active]!); }
          }}
        />
      </label>
      {options.length > 0 ? (
        <ul id="iss-link-options" ref={list} role="listbox" aria-label="Matching issues" className="iss-options">
          {options.map((option, index) => (
            <li
              key={refKey(option)}
              id={`iss-link-option-${index}`}
              role="option"
              aria-selected={active >= 0 ? active === index : (chosen !== null && refKey(chosen) === refKey(option))}
              tabIndex={-1}
              onClick={() => selectOption(option)}
              onKeyDown={(event) => {
                if (event.key === "Enter" || event.key === " ") { event.preventDefault(); selectOption(option); }
                else if (event.key === "ArrowDown") { setActiveIndex(Math.min(options.length - 1, index + 1)); moveListboxOption(list.current, event, 1); }
                else if (event.key === "ArrowUp") { setActiveIndex(Math.max(0, index - 1)); moveListboxOption(list.current, event, -1); }
              }}
            >
              <span className="iss-key">{option.display_key}</span><b>{option.title}</b>
              <span className="iss-state"><IssueGlyph state={option.state} size={12} />{stateWord(option.state)}</span><span className="iss-quiet">{TRACKER_NAMES[option.tracker]}</span>
            </li>
          ))}
        </ul>
      ) : <p className="iss-quiet">Search by number or words. Or paste an issue link.</p>}
      {error ?? searchError ? <p className="iss-link-error" role="alert">{error ?? searchError}</p> : null}
      <div className="iss-link-acts">
        <Button small onClick={onCancel}>Cancel</Button>
        <Button small tone="primary" type="submit" busy={busy}>Link</Button>
      </div>
    </form>
  );
}

export function IssueList({ thread, anchor, onOpen, sheet = false }: { thread: Thread; anchor: HTMLElement; onOpen(): void; sheet?: boolean }) {
  const { issues, unlinked } = useThreadIssues(thread.id);
  const [linking, setLinking] = useState(false);
  const phone = useLayoutWidth() === "phone";
  const onUnlinked = async (issue: IssueRef) => {
    const menu = anchor.closest("header")?.querySelector<HTMLElement>("[data-details-toggle]");
    const restore = root.current && (document.activeElement === document.body || root.current.contains(document.activeElement));
    unlinked(issue);
    // When the last link disappears the popover loses its trigger too.
    if (restore && menu) requestAnimationFrame(() => {
      if (!anchor.isConnected && document.activeElement === document.body) menu.focus();
    });
  };
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => { root.current?.querySelector<HTMLElement>(".iss-prow-open")?.focus(); }, [linking]);
  if (linking) return <div className="iss-pop" data-sheet={sheet || undefined}><LinkForm thread={thread} onDone={() => setLinking(false)} onCancel={() => setLinking(false)} /></div>;
  return (
    <div className="iss-pop" ref={root} data-sheet={sheet || undefined}>
      <div className="iss-pop-head">{issues.length === 1 ? "1 linked issue" : `${issues.length} linked issues`}</div>
      {issues.map((issue) => <Row key={refKey(issue)} thread={thread} issue={issue} phone={phone} onOpen={onOpen} onUnlinked={() => onUnlinked(issue)} />)}
      <button type="button" className="iss-link-open" aria-expanded={false} onClick={() => setLinking(true)}><Plus size={14} aria-hidden />Link an issue…</button>
    </div>
  );
}

/**
 * The header's issue chip, left of the pull request chip: the key and the state's shape for one issue, "Issues 3" for
 * several. A thread with none linked has no chip. It opens the list as a popover, or a bottom sheet on a phone.
 */
export function IssueChip({ thread }: { thread: Thread }) {
  const { issues } = useThreadIssues(thread.id);
  return issues.length ? <LinkedIssueChip key={thread.id} thread={thread} issues={issues} /> : null;
}

function LinkedIssueChip({ thread, issues }: { thread: Thread; issues: IssueRef[] }) {
  const [open, setOpen] = useState<{ anchor: HTMLElement; sheet: boolean } | null>(null);
  const sheet = useLayoutWidth() === "phone";
  const one = issues.length === 1 ? issues[0]! : null;
  const label = one ? one.display_key : `Issues ${issues.length}`;
  const everyClosed = issues.every((issue) => issue.state.category === "closed");
  return (
    <>
      <button
        type="button"
        className="iss-chip-btn"
        aria-label={one ? `Issues: ${one.display_key}` : label}
        aria-haspopup="dialog"
        aria-expanded={open !== null}
        data-pressed={open !== null || undefined}
        onClick={(event) => setOpen(open ? null : { anchor: event.currentTarget, sheet })}
      >
        <IssueGlyph state={one?.state ?? { category: everyClosed ? "closed" : "open", name: "" }} />
        {label}
      </button>
      {open ? (
        <ToolbarPopover anchor={open.anchor} triggerLabel={label} label="Issues" layout={open.sheet ? "sheet" : "popover"} width={392} closeNow={open.sheet && !sheet} onClose={() => setOpen(null)}>
          {(dismiss) =>
            open.sheet ? (
              <>
                <div className="pulls-sheet-top" data-sheet-handle>
                  <span className="pulls-grab" aria-hidden />
                  <div className="pulls-sheet-head"><b>{issues.length === 1 ? "Issue" : `${issues.length} linked issues`}</b><IconButton label="Close" onClick={dismiss}><X size={14} aria-hidden /></IconButton></div>
                </div>
                <div className="pulls-sheet-body"><IssueList anchor={open.anchor} thread={thread} sheet onOpen={dismiss} /></div>
              </>
            ) : <IssueList anchor={open.anchor} thread={thread} onOpen={dismiss} />
          }
        </ToolbarPopover>
      ) : null}
    </>
  );
}
