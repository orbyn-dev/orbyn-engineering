import { chiefChat } from "./decisions/threadDecisions";
import { PausedThreads } from "./decisions/PausedThreads";
import { useWorkspace } from "../../../product/state/workspace";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { isCrewTaskId, navigate, useRoute } from "../../../product/state/route";
import { ErrorState, Loading } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { useAreaOverride } from "../autopilot/approvals/areaOverride";
import { useWatchFocus } from "../autopilot/approvals/watchFocus";
import { useRepo } from "../autopilot/approvals/AutonomyAreas";
import { useCrewPreview } from "../autopilot/approvals/useCrew";
import { HELD } from "../autopilot/approvals/copy";
import { runWrite, useWrites } from "../writes/store";
import { ConfirmWrite, WriteStatus } from "../writes/TaskWrite";
import { useTerminalWaits } from "../../../product/state/terminalWaits";
import { useConnection, useConnectionKind } from "../../../product/state/connection";
import { viewOf, only } from "./assemble";
import type { NeedsAction, NeedsItem, NeedsKind } from "./model";
import { kindChips, NeedsBar, NeedsEmpty, NeedsList, replyDraftKey, updateReplyDrafts, useNarrow, type NeedsActions } from "./NeedsYou";
import { useNeedsYou, type NeedsState } from "./useNeedsYou";
import { useSharedNeeds } from "./NeedsYouShared";

const MAX_CONTINUITY_ENTRIES = 64;
const savedFilters = new Map<string, NeedsKind | "all">();
const savedScrollPositions = new Map<string, { main: number; scroller: number }>();

function setBounded<T>(map: Map<string, T>, key: string, value: T): void {
  map.delete(key);
  map.set(key, value);
  if (map.size > MAX_CONTINUITY_ENTRIES) {
    const oldest = map.keys().next().value;
    if (oldest !== undefined) map.delete(oldest);
  }
}

export function resetInboxContinuity(): void {
  savedFilters.clear();
  savedScrollPositions.clear();
}

/**
 * The Needs you inbox on live data. Nothing is drawn while Crew Preview is off. Held-command Approve and Deny both run
 * inline through the held-command client (Approve requires the desktop shell's presence confirmation). A demoted area's
 * Review opens Autopilot by area and its Override… opens the page's own menu; both stay person-only. Other task/merge
 * items route to Thread or Crew Activity. Nothing here merges or reverts anything.
 */
export function NeedsYouInbox({ requestId }: { requestId?: string } = {}) {
  // A service with Crew Preview off answers 404, and so does one with no Crew routes: both read as off, and no other route is read.
  const shared = useSharedNeeds();
  return shared ? <Inbox key={shared.inboxProject ?? "__all__"} project={shared.inboxProject} state={shared.state} requestId={requestId} /> : <PreviewInbox requestId={requestId} />;
}

function PreviewInbox({ requestId }: { requestId?: string }) {
  return useCrewPreview() ? <Alone requestId={requestId} /> : null;
}

/** Where no shared read is mounted (the Preview route), the inbox reads for itself. */
function Alone({ requestId }: { requestId?: string }) {
  // Standalone design previews use their fixture context. A live inbox uses the explicit scope.
  const repo = useRepo();
  const route = useRoute();
  const project = route.name === "crew" && route.tab === "inbox" ? route.repo ?? null : repo === "loading" || repo === null ? null : repo.id;
  const state = useNeedsYou(project);
  return <Inbox key={project ?? "__all__"} project={project} state={state} requestId={requestId} />;
}

function Inbox({ project, state, requestId }: { project: string | null; state: NeedsState; requestId?: string }) {
  const scopeKey = project ?? "__all__";
  const projects = useWorkspace((s) => s.projects.data);
  const threads = useWorkspace((s) => s.threads);
  const override = useAreaOverride({ project, reload: () => { if (state.status === "ready") void state.reloadAreas(); } });
  // Team opens a specific row. A later refresh must not hide it behind a saved filter.
  const [initialFilter] = useState(() => savedFilters.get(scopeKey) ?? "all");
  const [pickedFilter, setFilter] = useState<NeedsKind | "all">();
  const filter = pickedFilter ?? (requestId ? "all" : initialFilter);
  const pickFilter = useCallback(
    (next: NeedsKind | "all") => {
      if (next === "all") savedFilters.delete(scopeKey);
      else setBounded(savedFilters, scopeKey, next);
      setFilter(next);
    },
    [scopeKey],
  );
  const [narrowRef, narrow] = useNarrow();
  const rootRef = useRef<HTMLElement | null>(null);
  const ref = useCallback(
    (node: HTMLElement | null) => {
      rootRef.current = node;
      const cleanup = narrowRef(node);
      return () => {
        rootRef.current = null;
        if (typeof cleanup === "function") cleanup();
      };
    },
    [narrowRef],
  );
  const retryScroll = useRef<(() => void) | null>(null);
  const restoredForScope = useRef<string | null>(null);
  const route = useRoute();
  const behindSettings = route.name === "settings";
  useLayoutEffect(() => {
    // Settings borrows #main without unmounting the Inbox. Restore on its return.
    if (behindSettings) return;
    const root = rootRef.current;
    if (!root) return;
    const main = root.closest<HTMLElement>("#main, main");
    const scroller = root.closest<HTMLElement>(".ch-body-flush");
    const saved = savedScrollPositions.get(scopeKey);
    const hidden = Boolean(root.closest("[hidden]"));
    const hasSaved = !hidden && !requestId && saved !== undefined && (saved.main > 0 || saved.scroller > 0);
    if (main) {
      if (hasSaved) main.setAttribute("data-inbox-scroll-restored", "true");
      else main.removeAttribute("data-inbox-scroll-restored");
    }

    let raf = 0;
    if (!hidden && state.status === "ready" && restoredForScope.current !== scopeKey) {
      restoredForScope.current = scopeKey;
      if (!requestId) {
        if (saved) {
          if (main) main.scrollTop = saved.main;
          if (scroller) scroller.scrollTop = saved.scroller;
          // Retry after layout only where the initial scroll hasn't been superseded.
          let initialMain = main?.scrollTop;
          let initialScroller = scroller?.scrollTop;
          const retry = () => {
            if (root.closest("[hidden]")) return;
            if (main && main.scrollTop === initialMain) {
              main.scrollTop = saved.main;
              initialMain = main.scrollTop;
            }
            if (scroller && scroller.scrollTop === initialScroller) {
              scroller.scrollTop = saved.scroller;
              initialScroller = scroller.scrollTop;
            }
          };
          retryScroll.current = retry;
          raf = requestAnimationFrame(retry);
        } else {
          if (main) main.scrollTop = 0;
          if (scroller) scroller.scrollTop = 0;
        }
      }
    }

    const save = () => {
      if (root.closest("[hidden]")) return;
      if (state.status === "ready" && restoredForScope.current !== scopeKey) return;
      const nextMain = main?.scrollTop ?? 0;
      const nextScroller = scroller?.scrollTop ?? 0;
      if (nextMain === 0 && nextScroller === 0) savedScrollPositions.delete(scopeKey);
      else setBounded(savedScrollPositions, scopeKey, { main: nextMain, scroller: nextScroller });
    };

    main?.addEventListener("scroll", save, { passive: true });
    scroller?.addEventListener("scroll", save, { passive: true });
    return () => {
      retryScroll.current = null;
      if (raf) cancelAnimationFrame(raf);
      save();
      main?.removeEventListener("scroll", save);
      scroller?.removeEventListener("scroll", save);
      main?.removeAttribute("data-inbox-scroll-restored");
      // A kept Crew surface hides by unmounting its effects and showing by running them again:
      // restore the saved scroll on the next show instead of treating this scope as already restored.
      restoredForScope.current = null;
    };
  }, [scopeKey, state.status, requestId, behindSettings]);
  // The first rows can be too short to restore the offset, even after a frame.
  const checking = state.status === "ready" && state.checking;
  useLayoutEffect(() => {
    if (checking) return;
    retryScroll.current?.();
    retryScroll.current = null;
  }, [checking, scopeKey, state.status, requestId, behindSettings]);
  const [asking, setAsking] = useState<NeedsItem | null>(null);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const ops = useWrites((writes) => writes.ops);
  const remote = useConnection((connection) => connection.remote);
  const disconnected = useConnectionKind() !== null;
  const selected = route.name === "crew" ? route.repo : undefined;
  const activity = { name: "crew", tab: "activity", ...(selected ? { repo: selected } : {}) } as const;
  const ready = state.status === "ready" ? state : null;
  const items = useMemo(() => ready?.items ?? [], [ready]);
  const view = useMemo(() => viewOf(items), [items]);
  const shown = only(items, view.filters.some((one) => one.kind === filter) ? filter : "all");
  function refusedActionOff(item: NeedsItem, retry: boolean) {
    if (retry && ready?.checking) return "Checking for requests…";
    if (disconnected) return "Reconnect to continue";
    if (remote) return "Not available from another computer";
    const op = ops[item.ref];
    if (op?.phase === "busy") return "Waiting for the answer";
    return retry && op?.kind === "retry" && op.phase === "failed" && op.code === "task_busy" ? op.message : null;
  }

  // A refresh can reuse the task id for a different refusal, including one that only allows Dismiss.
  const retryItem = asking && items.find((item) =>
    item.kind === "could_not_start" && item.id === asking.id && item.ref === asking.ref &&
    item.project === asking.project && item.since === asking.since && item.from === asking.from &&
    item.cost === asking.cost && item.actions.some((action) => action.key === "retry") && !refusedActionOff(item, true),
  );
  useEffect(() => {
    if (asking && !retryItem) setAsking(null);
  }, [asking, retryItem]);

  const names = useMemo(() => new Map(projects?.map((project) => [project.id, project.name])), [projects]);
  const owned: NeedsItem[] = [];
  const unscoped: NeedsItem[] = [];
  const autonomy: NeedsItem[] = [];
  for (const item of shown) {
    const owner = item.project ?? (item.thread ? threads[item.thread]?.project_id : null);
    if (!owner) unscoped.push(item);
    else (item.kind === "autonomy" ? autonomy : owned).push({ ...item, projectName: names.get(owner) });
  }

  // Keep the ranked list while the project roster is unavailable. An unknown name is not an unassigned decision.
  const grouped = names.size > 0 || owned.length + autonomy.length === 0;
  if (state.status === "loading") return <Loading label="Checking for requests…" rows={4} />;
  if (state.status === "error") return (
    <>
      <ErrorState title="Couldn’t load Inbox" failure={state.failure} onRetry={state.retry} />
      {state.checkedAt ? <p className="ny-note">Last checked {new Date(state.checkedAt).toLocaleTimeString()}</p> : null}
    </>
  );

  const handlers: NeedsActions = {
    act(item: NeedsItem, action: NeedsAction, anchor: HTMLElement, event?: MouseEvent<HTMLButtonElement>) {
      const destination = item.project && (projects?.length ?? 0) > 1 ? { ...activity, repo: item.project } : activity;
      const session = item.thread ? threads[item.thread] : undefined;
      const workerQuestion = item.kind === "questions" && item.id.startsWith("question:") && session?.lifecycle?.relation === "subagent";
      const lead = session && !workerQuestion ? chiefChat(session) : item.thread;
      if (action.key === "open-thread" && lead) navigate({ name: "thread", id: lead });
      else if (item.kind === "terminal_attention") {
        // Open terminal goes to the thread and brings the terminal forward and writes nothing; answering stays in the thread.
        if (action.key === "dismiss") state.dismiss(item.id);
        else if (item.thread) useTerminalWaits.getState().open({ threadId: item.thread, terminalId: item.ref });
      }
      else if (item.kind === "could_not_start" && action.key === "dismiss") state.dismiss(item.id);
      else if (item.kind === "could_not_start" && action.key === "retry") setAsking(item);
      else if (item.kind === "could_not_stop") {
        // Stop again is the person's own cancel of the task; Open task goes to Activity.
        if (action.key === "stop-again") void runWrite("cancel", item.ref, "", state.retry);
        else navigate({ ...destination, ...(isCrewTaskId(item.ref) ? { task: item.ref } : {}) });
      }
      else if (item.kind === "manual_check") {
        navigate({ ...destination, ...(isCrewTaskId(item.ref) ? { task: item.ref } : {}) });
      }
      else if (item.kind === "merge" && action.key === "open-review") {
        navigate({ ...destination, filter: "reviewer", ...(isCrewTaskId(item.ref) ? { task: item.ref } : {}) });
      }
      else if (item.kind === "merge") {
        navigate({ ...destination, ...(isCrewTaskId(item.ref) ? { task: item.ref } : {}) });
      }
      else if (item.kind === "autonomy") {
        // The demotion's own actions (needsyou-demoted): the row's Review opens the area, Override… the page's menu, Dismiss is remembered here.
        if (action.key === "dismiss") state.dismiss(item.id);
        else if (action.key === "review") navigate({ name: "settings", section: "crew", crewPage: "areas", ...(project ? { repo: project } : {}) });
        else if (action.key === "override") {
          const row = state.areas.find((one) => one.area_key === item.ref);
          if (row) override.open(row, anchor);
        }
      }
      else if (action.key === "dismiss") state.dismiss(item.id);
      else if (action.key === "sign-in") navigate({ name: "settings", section: "providers" });
      else if (action.key === "deny") state.hold(item.ref)?.deny();
      else if (item.kind === "approval" && action.key === "approve") {
        if (event) state.hold(item.ref)?.approve(event);
      }
      else if (item.kind === "background") {
        if (lead) navigate({ name: "thread", id: lead });
        else if (item.id.startsWith("watch:")) {
          useWatchFocus.getState().ask(item.ref, item.project);
          navigate({ name: "crew", tab: "background", ...(item.project ? { repo: item.project } : {}) });
        } else navigate(destination);
      }
      else if (item.kind === "stopped") {
        if (lead) navigate({ name: "thread", id: lead });
        else navigate({ ...destination, ...(isCrewTaskId(item.ref) ? { task: item.ref } : {}) });
      }
      else if (item.kind === "main") {
        navigate({ ...destination, filter: "reviewer", ...(isCrewTaskId(item.ref) ? { task: item.ref } : {}) });
      }
      else if (action.key === "open") {
        navigate(destination);
      }
    },
    off(item, action) {
      if (item.kind === "could_not_start") return refusedActionOff(item, action.key === "retry");
      if (state.checking && ["approve", "deny", "retry", "stop-again", "override"].includes(action.key)) return "Checking for requests…";
      if (disconnected && ["approve", "deny", "retry", "stop-again", "override", "dismiss"].includes(action.key)) return "Reconnect to continue";
      if (item.kind === "could_not_stop") {
        if (action.key !== "stop-again") return null;
        if (remote) return "Not available from another computer";
        return ops[item.ref]?.phase === "busy" ? "Waiting for the answer" : null;
      }
      if (item.kind === "approval" && action.key === "approve") {
        const control = state.hold(item.ref);
        if (!control) return HELD.decided;
        if (control.remote) return HELD.remote;
        if (!control.desktop) return HELD.desktopOnly;
        if (control.busy || control.asking) return "Waiting for the answer";
        if (control.closed) return control.closed === "expired" ? HELD.expired : HELD.decided;
        return null;
      }
      if (action.key !== "deny") return null;
      const control = state.hold(item.ref);
      if (!control) return HELD.decided;
      if (control.busy) return "Waiting for the answer";
      if (control.closed) return control.closed === "expired" ? HELD.expired : HELD.decided;
      return control.remote ? HELD.remote : null;
    },
    answer(item, reply) {
      if (disconnected || !item.questionId) return Promise.resolve(false);
      return state.answer(item.questionId, reply).then((ok) => {
        if (ok) {
          const key = replyDraftKey(item);
          if (key) setDrafts((current) => updateReplyDrafts(current, key, ""));
        }
        return ok;
      });
    },
    replyDraft(item) {
      const key = replyDraftKey(item);
      return key ? (drafts[key] ?? "") : "";
    },
    setReplyDraft(item, value) {
      const key = replyDraftKey(item);
      if (!key) return;
      setDrafts((current) => updateReplyDrafts(current, key, value));
    },
    replyState(item) {
      if (!item.questionId) return { busy: false, error: null };
      const current = state.answering[item.questionId];
      return {
        busy: current?.busy ?? false,
        error: current?.error ?? null,
        disabled: disconnected ? "Reconnect to reply" : remote ? "Not available from another computer" : null,
      };
    },
  };
  const errors = items.flatMap((item) => {
    if (item.kind !== "approval" || item.thread) return [];
    const control = state.hold(item.ref);
    const message = control?.error ?? (control?.refused ? `${HELD.refused} ${HELD.refusedNote}` : null);
    return message ? [{ id: item.id, message }] : [];
  });

  return (
    <section ref={ref} className="ny-root" aria-label="Needs you">
      {items.length === 0 && state.partial.length === 0 ? (
        <NeedsEmpty
          title={project ? "No pending requests for this project" : "No pending requests"}
          action={<Button small onClick={() => navigate(activity)}>View activity</Button>}
        />
      ) : (
        <>
          <NeedsBar<NeedsKind | "all"> chips={kindChips(view, items.length)} active={view.filters.some((one) => one.kind === filter) ? filter : "all"} onPick={pickFilter} />
          {state.partial.length && state.checkedAt ? <p className="ny-note">Last checked {new Date(state.checkedAt).toLocaleTimeString()}</p> : null}
          <NeedsList items={grouped ? [...owned, ...unscoped, ...autonomy] : shown} unscopedAt={grouped && unscoped.length ? owned.length : undefined} requestId={requestId} narrow={narrow} handlers={handlers} errors={state.partial} onRetry={state.retry} />
          {shown.some((item) => item.id.startsWith("twice:")) ? (
            <p className="ny-note">See Activity for task history.</p>
          ) : null}
          {items.filter((item) => item.kind === "could_not_start" || item.kind === "could_not_stop").map((item) => <WriteStatus key={item.id} id={item.ref} op={ops[item.ref]} />)}
          {errors.map((one) => <p key={one.id} className="ny-note" role="alert">{one.message}</p>)}
          {state.noticeFailure ? <p className="ny-note" role="alert">{state.noticeFailure.message}</p> : null}
        </>
      )}
      {state.dismissFailure ? <p className="ny-note" role="alert">{state.dismissFailure.message}</p> : null}
      <PausedThreads project={project} />
      {retryItem ? (
        <ConfirmWrite
          kind="retry"
          name={retryItem.from}
          onClose={() => setAsking(null)}
          onConfirm={(reason) => {
            setAsking(null);
            void runWrite("retry", retryItem.ref, reason, state.retry);
          }}
        />
      ) : null}
      {override.node}
    </section>
  );
}
