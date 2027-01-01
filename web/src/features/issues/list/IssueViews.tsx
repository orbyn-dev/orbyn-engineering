import { Check, MoreHorizontal } from "lucide-react";
import "./views.css";
import { useEffect, useId, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { Button, IconButton } from "../../../ui/controls";
import type { IssueQuery } from "../contract";
import {
  addView, deleteView, forgetView, hasSomething, limitProblem, matches, nameProblem, queryOf, readViews, renameView, summary, tryReadViews, updateView, viewOf,
  type SavedView, type ViewsRead,
} from "../model/views";

const CANT_SAVE = "Views can’t be saved in this browser. Nothing changed.";

const focusWithinOrBody = (container: HTMLElement | null) => {
  const active = document.activeElement;
  return !active || active === document.body || Boolean(container?.contains(active));
};

type PendingFocus =
  | { kind: "save" }
  | { kind: "more"; name: string }
  | { kind: "afterDelete"; fallbackName: string | null };

/** The views stored in this browser, read again whenever `refresh` runs (each time the menu opens, and after every change). */
export function useViews() {
  const [read, setRead] = useState<ViewsRead>(readViews);
  return { ...read, refresh: () => setRead((current) => tryReadViews() ?? current) };
}
export type ViewsStore = ReturnType<typeof useViews>;

/** The Views control's words: its name, then "edited" once the filters no longer match what it stores. */
export function viewsLabel(applied: SavedView | null, query: IssueQuery, sortOffered: boolean): { name: string; edited: boolean } {
  return applied ? { name: applied.name, edited: !matches(applied, query, sortOffered) } : { name: "Views", edited: false };
}

/** The name field of the save and rename forms: one red sentence under it, and Save off while the sentence shows. */
function NameForm({ initial, label, problem, summaryLine, failure, onSubmit, onCancel }: { initial: string; label: string; problem(name: string): string | null; summaryLine?: string; failure: string | null; onSubmit(name: string): void; onCancel(): void }) {
  const [name, setName] = useState(initial);
  const [touched, setTouched] = useState(false);
  const id = useId();
  const refused = problem(name);
  // An empty name is only said once the person has typed in the field; a limit or a taken name is said at once.
  const shown = refused !== null && (touched || name !== "" || !/empty/.test(refused)) ? refused : null;
  return (
    <form className="iss-view-form" onSubmit={(event: FormEvent) => { event.preventDefault(); if (refused === null) onSubmit(name.trim()); }}>
      <label htmlFor={id} className="iss-edit-label">{label}</label>
      <input id={id} type="text" value={name} autoFocus aria-invalid={shown !== null || undefined} aria-describedby={`${id}-note`} onChange={(event) => { setName(event.target.value); setTouched(true); }} />
      <div id={`${id}-note`}>
        {summaryLine ? <p className="iss-view-sum">{summaryLine}</p> : null}
        {shown ? <p className="iss-edit-error" role="alert">{shown}</p> : null}
      </div>
      <div className="iss-view-foot">
        <Button small tone="quiet" onClick={onCancel}>Cancel</Button>
        <Button small tone="primary" type="submit" disabled={refused !== null}>Save</Button>
      </div>
      {failure ? <p className="iss-edit-error" role="alert">{failure}</p> : null}
    </form>
  );
}

type Mode = { kind: "list" } | { kind: "save" } | { kind: "rename"; name: string } | { kind: "delete"; name: string };

/** The saved views menu (issues-views-empty, -menu, -save, -save-refused, -applied, -row-menu, -failed). Nothing here reaches the service. */
export function ViewsPanel({ query, sortOffered, store, applied, onApplied, onApply, dismiss }: {
  query: IssueQuery;
  sortOffered: boolean;
  store: ViewsStore;
  applied: string | null;
  onApplied(name: string | null): void;
  onApply(next: IssueQuery): void;
  dismiss(): void;
}) {
  const [mode, setMode] = useState<Mode>({ kind: "list" });
  const [menuFor, setMenuFor] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const prefix = useId();
  const rootRef = useRef<HTMLDivElement>(null);
  const rowMenuRef = useRef<HTMLDivElement>(null);
  const moreBtnRefs = useRef(new Map<string, HTMLButtonElement>());
  const saveTriggerRef = useRef<HTMLButtonElement>(null);
  const deleteCancelRef = useRef<HTMLButtonElement>(null);
  const pendingFocusRef = useRef<PendingFocus | null>(null);
  const current = store.views.find((view) => view.name === applied) ?? null;
  const edited = current !== null && !matches(current, query, sortOffered);
  const fail = () => { setFailure(CANT_SAVE); store.refresh(); };
  const focusContainer = () => {
    const root = rootRef.current;
    if (!root) return;
    if (!root.hasAttribute("tabindex")) root.tabIndex = -1;
    root.focus();
  };
  const back = (target?: PendingFocus) => {
    pendingFocusRef.current = target && focusWithinOrBody(rootRef.current) ? target : null;
    setMode({ kind: "list" });
    setMenuFor(null);
    setFailure(null);
    store.refresh();
  };
  // The names are checked against what is stored now, not against what the menu drew when it opened.
  const fresh = () => tryReadViews()?.views ?? store.views;

  useLayoutEffect(() => {
    if (menuFor === null) return;
    if (!focusWithinOrBody(rootRef.current)) return;
    rowMenuRef.current?.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
  }, [menuFor]);

  useEffect(() => {
    if (menuFor === null || mode.kind !== "list") return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (
        event.key !== "Escape" ||
        event.defaultPrevented ||
        event.isComposing ||
        !rowMenuRef.current?.isConnected ||
        !focusWithinOrBody(rootRef.current)
      ) {
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      const triggerName = menuFor;
      setMenuFor(null);
      moreBtnRefs.current.get(triggerName)?.focus();
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [menuFor, mode.kind]);

  const deleteTarget = mode.kind === "delete" ? mode.name : null;
  useLayoutEffect(() => {
    if (mode.kind !== "delete") return;
    if (focusWithinOrBody(rootRef.current)) deleteCancelRef.current?.focus();
  }, [mode.kind, deleteTarget]);

  useLayoutEffect(() => {
    if (mode.kind !== "list" || !pendingFocusRef.current) return;
    const pending = pendingFocusRef.current;
    pendingFocusRef.current = null;
    if (!focusWithinOrBody(rootRef.current)) return;
    if (pending.kind === "save") {
      if (saveTriggerRef.current && !saveTriggerRef.current.disabled) saveTriggerRef.current.focus();
      else focusContainer();
      return;
    }
    if (pending.kind === "more") {
      const btn = moreBtnRefs.current.get(pending.name);
      if (btn?.isConnected) btn.focus();
      else focusContainer();
      return;
    }
    if (pending.fallbackName) {
      const btn = moreBtnRefs.current.get(pending.fallbackName);
      if (btn?.isConnected) {
        btn.focus();
        return;
      }
    }
    if (saveTriggerRef.current && !saveTriggerRef.current.disabled) saveTriggerRef.current.focus();
    else focusContainer();
  }, [mode, store.views]);

  const save = (name: string) => {
    const latest = fresh();
    if (limitProblem(latest) || nameProblem(name, latest)) { store.refresh(); return; }
    if (!addView(viewOf(name, query))) return fail();
    onApplied(name);
    store.refresh();
    dismiss();
  };
  const update = () => {
    if (!current) return;
    if (!updateView(viewOf(current.name, query))) return fail();
    store.refresh();
    dismiss();
  };
  const rename = (from: string, to: string) => {
    if (!renameView(from, to)) return fail();
    if (applied === from) onApplied(to);
    back({ kind: "more", name: to });
  };
  const remove = (name: string) => {
    const index = store.views.findIndex((view) => view.name === name);
    const fallbackName =
      (index >= 0 ? store.views[index + 1]?.name ?? store.views[index - 1]?.name : undefined) ?? null;
    if (!deleteView(name)) return fail();
    if (applied === name) onApplied(null);
    back({ kind: "afterDelete", fallbackName });
  };

  if (mode.kind === "save") {
    return (
      <div ref={rootRef} className="iss-views" aria-label="Save current filters">
        <NameForm initial="" label="Name" problem={(name) => limitProblem(fresh()) ?? nameProblem(name, fresh())} summaryLine={summary(viewOf("", query))} failure={failure} onSubmit={save} onCancel={() => back({ kind: "save" })} />
      </div>
    );
  }

  const nothing = !hasSomething(query);
  return (
    <div ref={rootRef} className="iss-views">
      {store.views.length === 0 ? <p className="iss-quiet iss-view-none">No saved views yet.</p> : (
        <ul className="iss-view-list">
          {store.views.map((view, index) => {
            const mine = mode.kind !== "list" && mode.name === view.name ? mode : null;
            if (mine?.kind === "rename") {
              return (
                <li key={view.name}>
                  <NameForm initial={view.name} label="Name" problem={(name) => nameProblem(name, fresh(), view.name)} failure={failure} onSubmit={(name) => rename(view.name, name)} onCancel={() => back({ kind: "more", name: view.name })} />
                </li>
              );
            }
            if (mine?.kind === "delete") {
              return (
                <li key={view.name} className="iss-view-ask">
                  <span>Delete “{view.name}”?</span>
                  <div className="iss-view-foot">
                    <Button ref={deleteCancelRef} small tone="quiet" onClick={() => back({ kind: "more", name: view.name })}>Cancel</Button>
                    <Button small tone="danger" onClick={() => remove(view.name)}>Delete</Button>
                  </div>
                  {failure ? <p className="iss-edit-error" role="alert">{failure}</p> : null}
                </li>
              );
            }
            const open = menuFor === view.name;
            return (
              <li key={view.name} className="iss-view-row">
                <button type="button" className="iss-pick" aria-pressed={view.name === applied} aria-label={view.name} aria-describedby={`${prefix}-row-${index}`} onClick={() => { onApplied(view.name); onApply(queryOf(view, query.tracker, sortOffered)); dismiss(); }}>
                  <span className="iss-pick-name"><b>{view.name}</b><span id={`${prefix}-row-${index}`}>{summary(view)}</span></span>
                  {view.name === applied ? <Check size={14} aria-hidden /> : null}
                </button>
                <IconButton
                  ref={(element) => {
                    if (element) moreBtnRefs.current.set(view.name, element);
                    else moreBtnRefs.current.delete(view.name);
                  }}
                  label={`More actions for ${view.name}`}
                  aria-haspopup="menu"
                  aria-expanded={open}
                  onClick={() => setMenuFor(open ? null : view.name)}
                >
                  <MoreHorizontal size={14} aria-hidden />
                </IconButton>
                {open ? (
                  <div ref={rowMenuRef} className="iss-view-menu" role="menu" aria-label={`${view.name} actions`}>
                    <button type="button" role="menuitem" onClick={() => { setFailure(null); setMenuFor(null); setMode({ kind: "rename", name: view.name }); }}>Rename</button>
                    <button type="button" role="menuitem" onClick={() => { setFailure(null); setMenuFor(null); setMode({ kind: "delete", name: view.name }); }}>Delete</button>
                  </div>
                ) : null}
              </li>
            );
          })}
        </ul>
      )}
      {store.unreadable.map((one) => (
        <p key={one.index} className="iss-view-lost" role="status">
          1 saved view couldn’t be read and was left out.
          <button type="button" className="iss-clear" onClick={() => { if (forgetView(one.index)) { setFailure(null); store.refresh(); } else fail(); }}>Forget it</button>
        </p>
      ))}
      <div className="iss-view-actions">
        {edited ? (
          <>
            <button type="button" className="iss-pop-foot" onClick={update}>Update this view</button>
            <button ref={saveTriggerRef} type="button" className="iss-pop-foot" onClick={() => { setFailure(null); setMenuFor(null); setMode({ kind: "save" }); }}>Save as new view…</button>
          </>
        ) : (
          <button ref={saveTriggerRef} type="button" className="iss-pop-foot" disabled={nothing} aria-describedby={nothing ? `${prefix}-nothing` : undefined} onClick={() => { setFailure(null); setMenuFor(null); setMode({ kind: "save" }); }}>Save current filters…</button>
        )}
        {nothing && !edited ? <p id={`${prefix}-nothing`} className="iss-quiet iss-view-note">Nothing to save: no filters set and the default sort.</p> : null}
        {failure && mode.kind === "list" ? <p className="iss-edit-error" role="alert">{failure}</p> : null}
      </div>
    </div>
  );
}
