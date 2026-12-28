import { Pencil, Plus } from "lucide-react";
import { useEffect, useId, useRef, useState, type RefObject } from "react";
import { createStore, useStore } from "zustand";
import { useQueuePlace } from "../../../lib/useQueueReturn";
import { ApiFailure } from "../../../api/client";
import { Button } from "../../../ui/controls";
import { issuesApi, markNotOffered } from "../api";
import { TRACKER_NAMES, type IssueCandidates, type IssueDetail, type IssuePerson, type TrackerKind } from "../contract";
import { ASSIGNEES_MAX, BODY_MAX, LABELS_MAX, assigneeChoice, byteLength, routeAbsent, updateProblem } from "../model/edit";
import { capped, reasonOf } from "../model/model";

/**
 * The editors of an issue page (issue-write-title, issue-write-description, -description-refused, -labels, -assignees, -not-offered): the title, the description, and
 * the label and assignee pickers the create dialog shares. Every one of them follows the same rules:
 *
 * - The text is the tracker's, and what the person types goes back as a field value. It is shown only through React text and a
 *   controlled `textarea`, never as markup.
 * - One click is one write. `write` is the page's own guard: while one write is in flight a second is refused, so two clicks, or a
 *   description and a label write together, never run side by side. It answers the updated issue, which the page then shows.
 * - A failed write changes nothing on the page and loses nothing typed: the draft or the selection stays, and the form says why.
 * - A list over a limit is refused on this side (`updateProblem`) before anything is sent.
 * - A 405, a 404 that is not `not_found`, or the SPA fallback's own 404 `not_found` (its message is `NO_SUCH_ROUTE`) means this
 *   service has no such route: the controls are omitted. A route's own `not_found` is its answer about the issue, and
 *   stays one.
 */

/** The page's write guard: runs one write, answers the updated issue, and answers `null` without calling when one is already running. */
export type IssueWriter = (call: () => Promise<IssueDetail>) => Promise<IssueDetail | null>;

export interface EditProps {
  issue: IssueDetail;
  /** Whether the service has said it offers the writes. Otherwise the controls are omitted. */
  offered: boolean;
  write: IssueWriter;
  writing: boolean;
}

/** What a failed write says, and whether it also means the route is not there. */
function failureWords(failure: unknown): string {
  if (failure instanceof ApiFailure && routeAbsent(failure.status, failure.code, failure.message)) {
    markNotOffered("edit");
    return "This service does not offer editing yet. Nothing changed.";
  }
  return `${reasonOf(failure)} Nothing changed.`;
}

interface Draft { original: string; value: string; error: string | null }
// Both editors mount together. Each needs its own queue slot from the first render.
const titleDrafts = () => createStore<Record<string, Draft>>(() => ({}));
const descriptionDrafts = () => createStore<Record<string, Draft>>(() => ({}));
export type TextEdit = EditProps & { writeKey: string; refreshing: boolean };

// The queue outlives layout switches. Use the same host, client and issue identity as the write guard.
function useTextDraft({ issue, writeKey: key, writing, write, offered, refreshing }: TextEdit, field: "title" | "body") {
  const drafts = useQueuePlace(field === "title" ? titleDrafts : descriptionDrafts);
  const entry = useStore(drafts, (all) => all[key]);
  const current = issue[field];
  const draft = entry?.value ?? "";
  const changed = !!entry && entry.original !== current;
  const error = changed ? "This field changed elsewhere. Copy your draft and cancel to see the latest version." : entry?.error;
  const problem = updateProblem(field === "title" ? { title: draft } : { body: draft });
  const blocked = refreshing || !offered || !entry || changed || problem !== null || draft === current;
  const start = () => drafts.setState({ [key]: { original: current, value: current, error: null } });
  const setDraft = (value: string) => {
    if (entry) drafts.setState({ [key]: { ...entry, value } });
  };
  const cancel = () => {
    const next = { ...drafts.getState() };
    delete next[key];
    drafts.setState(next, true);
  };
  const save = async () => {
    if (writing || blocked || !entry) return;
    const pending = entry.error ? { ...entry, error: null } : entry;
    try {
      const done = await write(() => {
        // Clear the previous failure only when the page accepts this retry.
        if (pending !== entry) drafts.setState({ [key]: pending });
        return issuesApi().update(issue, field === "title" ? { title: draft } : { body: draft });
      });
      if (done && drafts.getState()[key] === pending) cancel();
    } catch (failure) {
      if (drafts.getState()[key] === pending) drafts.setState({ [key]: { ...pending, error: failureWords(failure) } });
    }
  };
  return { editing: !!entry, draft, error, problem, blocked, start, setDraft, cancel, save };
}

function useEditorFocus(open: boolean, wait: boolean, target: RefObject<HTMLElement | null>, trigger: RefObject<HTMLElement | null>) {
  const was = useRef(false);
  const restore = useRef(false);
  useEffect(() => {
    if (open) { was.current = true; restore.current = false; target.current?.focus(); }
    else if (was.current) { was.current = false; restore.current = true; }
  }, [open, target]);
  useEffect(() => {
    if (!open && !wait && restore.current) {
      restore.current = false;
      if (!document.activeElement || document.activeElement === document.body) trigger.current?.focus();
    }
  }, [open, wait, trigger]);
}

/** The description pencil and the inline editor replace each other in the issue body. */
export function useDescriptionEditor(props: TextEdit) {
  const { offered, writing } = props;
  const { editing, draft, error, problem, blocked, start, setDraft, cancel, save } = useTextDraft(props, "body");
  const field = useId();
  const area = useRef<HTMLTextAreaElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  useEditorFocus(editing, writing, area, trigger);
  const bytes = byteLength(draft);
  const pencil = !offered && !editing ? null : (
    <button ref={trigger} type="button" className="iss-icb" aria-label="Edit description" aria-expanded={editing} disabled={editing || writing} onClick={start}>
      <Pencil size={13} aria-hidden />
    </button>
  );
  const editor = editing ? (
    <form
      className="iss-edit"
      onSubmit={(event) => { event.preventDefault(); void save(); }}
      onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); if (!writing) cancel(); } }}
    >
      <label htmlFor={field} className="iss-edit-label">Description</label>
      <textarea
        id={field}
        ref={area}
        rows={10}
        value={draft}
        disabled={writing}
        aria-invalid={problem !== null || undefined}
        onChange={(event) => setDraft(event.target.value)}
      />
      <div className="iss-edit-foot">
        {problem !== null || bytes >= BODY_MAX * 0.8 ? (
          <span className={problem ? "iss-edit-count iss-edit-over" : "iss-edit-count iss-quiet"}>{Math.ceil(bytes / 1024)} of {BODY_MAX / 1024} KiB</span>
        ) : null}
        <Button small onClick={cancel} disabled={writing}>Cancel</Button>
        <Button small tone="primary" type="submit" busy={writing} disabled={blocked}>Save</Button>
      </div>
      {problem ? <p className="iss-edit-error" role="alert">{problem}</p> : null}
      {error ? <p className="iss-edit-error" role="alert">{error}</p> : null}
    </form>
  ) : null;
  return { pencil, editor, editing };
}

/**
 * The issue's title in its page bar: the heading, and the pencil that edits it. While the form is open it takes the heading's
 * place in the bar, as the pull request page does; there is no separate card for it. It writes through the page's own guard,
 * so it shares the one-write-at-a-time rule with the description and the pickers, and a draft stays beside its refusal.
 * The panel tab stays read only: its comment says the tracker is where an issue is written.
 */
export function IssueTitle(props: TextEdit) {
  const { issue, offered, writing } = props;
  const { editing, draft, error, problem, blocked, start, setDraft, cancel, save } = useTextDraft(props, "title");
  const input = useRef<HTMLInputElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  useEditorFocus(editing, writing, input, trigger);
  if (editing) {
    return (
      <form
        className="iss-title-form"
        onSubmit={(event) => { event.preventDefault(); void save(); }}
        onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); if (!writing) cancel(); } }}
      >
        <input
          ref={input}
          aria-label="Title"
          value={draft}
          disabled={writing}
          aria-invalid={problem !== null || undefined}
          onChange={(event) => setDraft(event.target.value)}
        />
        <Button small tone="primary" type="submit" busy={writing} disabled={blocked}>Save</Button>
        <Button small onClick={cancel} disabled={writing}>Cancel</Button>
        {problem ? <p className="iss-edit-error" role="alert">{problem}</p> : null}
        {error ? <p className="iss-edit-error" role="alert">{error}</p> : null}
      </form>
    );
  }
  const pencil = !offered ? null : (
    <button ref={trigger} type="button" className="iss-icb" aria-label="Edit title" aria-expanded={false} disabled={writing} onClick={start}>
      <Pencil size={13} aria-hidden />
    </button>
  );
  return (
    <span className="iss-title-line">
      <h1 tabIndex={-1} data-page-title title={issue.title}>{issue.title}</h1>
      {pencil}
    </span>
  );
}

type Kind = "labels" | "assignees";

/** The trackers whose issues hold one assignee at most (the core refuses a second with 400, which stays as a backstop). */
const ONE_ASSIGNEE: readonly TrackerKind[] = ["azure_devops", "linear"];

/** One row of a picker: the key the list checks it by, the words it shows, and an assignee's login when the row is a person. */
interface Item {
  /** A label's name, or an assignee's login. */
  id: string;
  name: string;
  /** An assignee's login, when the row is a person. */
  login?: string;
}

/** What a picker hands back on Apply: the labels' names, or the assignees with the id their write sends. */
export interface PickChoice {
  labels?: string[];
  assignees?: { login: string; id: string }[];
}

/** Every choice a picker lists: what is already chosen first, then the candidates, each name once. */
function itemsFor(kind: Kind, mine: { labels: string[]; assignees: { login: string }[] }, candidates: IssueCandidates | null): Item[] {
  const seen = new Set<string>();
  const items: Item[] = [];
  const add = (item: Item) => { if (!seen.has(item.id)) { seen.add(item.id); items.push(item); } };
  if (kind === "labels") {
    for (const name of mine.labels) add({ id: name, name });
    for (const label of candidates?.labels ?? []) add({ id: label.name, name: label.name });
    return items;
  }
  for (const who of mine.assignees) add({ id: who.login, name: who.login, login: who.login });
  for (const who of candidates?.assignees ?? []) add({ id: who.login, name: who.name ? `${who.login} · ${who.name}` : who.login, login: who.login });
  return items;
}

interface PickerProps {
  kind: Kind;
  /** The tracker and scope the candidates are read for: an issue, or the scope a new issue goes into. */
  target: Pick<IssueDetail, "tracker" | "scope">;
  /** The items chosen now, by their key (a label's name, an assignee's login). */
  current: string[];
  /** What is already chosen, drawn first and checked: the issue's own labels and people, or nothing for a new issue. */
  mine: { labels: string[]; assignees: { login: string }[] };
  /** Whether the service offers the writes; otherwise the plus is omitted. */
  offered: boolean;
  /** A write in flight: the picker's own controls are off. */
  busy: boolean;
  /** The plus's accessible name and the picker's heading, in the frame's words ("Change labels", "Choose labels"). */
  label: string;
  /** Called with the whole new set on Apply and the candidates it was resolved from; a rejection is shown as the page does and keeps the picker open. */
  save(choice: PickChoice, candidates: readonly IssuePerson[]): Promise<boolean> | boolean;
}

/**
 * The plus of a Labels or Assignees row and the picker it opens. The candidates are read when it opens, one read at a time (a
 * reopen drops the one still on its way), and the whole new set goes to `save` on Apply. The issue page writes it and the
 * new-issue dialog holds it, so the reading, filtering, limits and refusals live in one place.
 */
export function Picker({ kind, target, current, mine, offered, busy, label, save }: PickerProps) {
  const [open, setOpen] = useState(false);
  const [read, setRead] = useState<{ status: "loading" } | { status: "error"; message: string } | { status: "ready"; data: IssueCandidates }>({ status: "loading" });
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [filter, setFilter] = useState("");
  const [error, setError] = useState<string | null>(null);
  const request = useRef<AbortController | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const heading = useRef<HTMLElement>(null);
  const filterInput = useRef<HTMLInputElement>(null);
  const focusedFilter = useRef(false);
  const group = useId();
  const noun = kind === "labels" ? "labels" : "assignees";
  // Azure DevOps and Linear hold one assignee at most: a pick replaces the person, and Unassign clears it.
  const single = kind === "assignees" && ONE_ASSIGNEE.includes(target.tracker);
  const limit = kind === "labels" ? LABELS_MAX : single ? 1 : ASSIGNEES_MAX;
  useEffect(() => () => request.current?.abort(), []);
  useEditorFocus(open, busy, heading, trigger);
  useEffect(() => {
    if (!open) { focusedFilter.current = false; return; }
    if (read.status === "ready" && !focusedFilter.current) {
      focusedFilter.current = true;
      const active = document.activeElement;
      if (!active || active === document.body || active === heading.current || active === trigger.current) filterInput.current?.focus();
    }
  }, [open, read.status]);

  const load = () => {
    request.current?.abort();
    const asked = new AbortController();
    request.current = asked;
    setRead({ status: "loading" });
    issuesApi().candidates(target, asked.signal).then(
      (data) => { if (!asked.signal.aborted) setRead({ status: "ready", data }); },
      (failure: unknown) => { if (!asked.signal.aborted) setRead({ status: "error", message: failureWords(failure).replace(/ Nothing changed\.$/, "") }); },
    );
  };
  const openIt = () => {
    focusedFilter.current = false;
    setPicked(new Set(current));
    setFilter("");
    setError(null);
    setOpen(true);
    load();
  };
  const close = () => { request.current?.abort(); setOpen(false); };

  if (!offered && !open) return null;
  const button = (
    <button ref={trigger} type="button" className="iss-icb" aria-label={label} aria-expanded={open} disabled={open || busy} onClick={openIt}>
      <Plus size={13} aria-hidden />
    </button>
  );
  if (!open) return button;

  const candidates = read.status === "ready" ? read.data : null;
  const items = itemsFor(kind, mine, candidates);
  const wanted = filter.trim().toLowerCase();
  const shown = items.filter((item) => item.name.toLowerCase().includes(wanted)).slice(0, 250);
  const chosen = items.filter((item) => picked.has(item.id));
  const tooMany = picked.size > limit;
  const unchanged = picked.size === current.length && current.every((id) => picked.has(id));
  const problem = tooMany ? `An issue can have at most ${limit} ${noun}.` : null;
  const pickOne = (id: string | null) => setPicked(new Set(id === null ? [] : [id]));
  const replaced = single && current.length === 1 && picked.size === 1 && !picked.has(current[0]!) ? { from: current[0]!, to: [...picked][0]! } : null;
  const toggle = (id: string) => setPicked((now) => { const next = new Set(now); if (next.has(id)) next.delete(id); else next.add(id); return next; });
  const apply = async () => {
    if (busy || problem || unchanged || read.status !== "ready") return;
    setError(null);
    let choice: PickChoice;
    if (kind === "labels") {
      choice = { labels: chosen.map((item) => item.name) };
    } else {
      // A person goes out by the candidate's `id`, never by a login typed by hand. A current assignee the candidates do not
      // carry has no id here: GitHub, Forgejo and Azure DevOps take her login as one, while GitLab and Linear key a person by
      // another id, so that apply is refused here rather than dropping her or sending her login as an id. A display name two
      // candidates carry is refused by the same call, and the candidates go with the ids so the wire body can check them again.
      const built = assigneeChoice(target.tracker, chosen.flatMap((item) => item.login === undefined ? [] : [item.login]), candidates?.assignees ?? []);
      if ("problem" in built) { setError(built.problem); return; }
      choice = { assignees: built.people };
    }
    try {
      if (await save(choice, candidates?.assignees ?? [])) setOpen(false);
    } catch (failure) {
      setError(failureWords(failure));
    }
  };
  return (
    <>
      {button}
      <form className="iss-edit iss-pick-form" role="group" aria-labelledby={group} onSubmit={(event) => { event.preventDefault(); void apply(); }} onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); if (!busy) close(); } }}>
        <b id={group} ref={heading} tabIndex={-1}>{single ? "Assign one person" : label}</b>
        {read.status === "loading" ? <p className="iss-quiet" role="status">Loading {noun}…</p> : null}
        {read.status === "error" ? (
          <div className="iss-start-fail" role="alert">
            <span className="iss-quiet">Couldn’t read the {noun}. {read.message}</span>
            <Button small onClick={load}>Retry</Button>
          </div>
        ) : null}
        {read.status === "ready" ? (
          <>
            <input ref={filterInput} type="search" aria-label={`Filter ${noun}`} placeholder={`Filter ${noun}`} value={filter} onChange={(event) => setFilter(event.target.value)} />
            <ul className="iss-pick-items">
              {single && current.length > 0 ? (
                <li>
                  <label>
                    <input type="radio" name={group} checked={picked.size === 0} disabled={busy} onChange={() => pickOne(null)} />
                    <span>Unassign</span>
                  </label>
                </li>
              ) : null}
              {shown.length === 0 ? <li className="iss-quiet">{items.length === 0 ? `No ${noun} to choose from.` : `No ${noun} match.`}</li> : shown.map((item) => (
                <li key={item.id}>
                  <label>
                    {single
                      ? <input type="radio" name={group} checked={picked.has(item.id)} disabled={busy} onChange={() => pickOne(item.id)} />
                      : <input type="checkbox" checked={picked.has(item.id)} disabled={busy} onChange={() => toggle(item.id)} />}
                    <span>{capped(item.name, 80)}</span>
                  </label>
                </li>
              ))}
            </ul>
            {replaced ? <p className="iss-quiet">Choosing {replaced.to} replaces {replaced.from}. Only one person can be assigned on {TRACKER_NAMES[target.tracker]}.</p> : null}
            {read.data.truncated ? <p className="iss-quiet">The list is cut short. One that is missing may still exist.</p> : null}
          </>
        ) : null}
        {problem ? <p className="iss-edit-error" role="alert">{problem}</p> : null}
        {error ? <p className="iss-edit-error" role="alert">{error}</p> : null}
        <div className="iss-edit-foot">
          <Button small onClick={close} disabled={busy}>Cancel</Button>
          <Button small tone="primary" type="submit" busy={busy} disabled={read.status !== "ready" || problem !== null || unchanged}>Apply</Button>
        </div>
      </form>
    </>
  );
}

/** The Labels or Assignees plus of an issue page: the whole new set goes in one `POST /api/issues/item/update`. */
export function PickerEditor({ kind, issue, offered, write, writing }: EditProps & { kind: Kind }) {
  return (
    <Picker
      kind={kind}
      target={issue}
      current={kind === "labels" ? issue.labels.map((one) => one.name) : issue.assignees.map((who) => who.login)}
      mine={{ labels: issue.labels.map((one) => one.name), assignees: issue.assignees.map((who) => ({ login: who.login })) }}
      offered={offered}
      busy={writing}
      label={kind === "labels" ? "Change labels" : "Change assignees"}
      save={async (choice, candidates) => {
        const input = kind === "labels" ? { labels: choice.labels ?? [] } : { assignees: (choice.assignees ?? []).map((who) => who.id) };
        return (await write(() => issuesApi().update(issue, input, candidates))) !== null;
      }}
    />
  );
}
