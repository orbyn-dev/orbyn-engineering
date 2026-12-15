import { useMemo, useState, type MouseEvent } from "react";
import { isCrewTaskId, navigate, useRoute } from "../../../product/state/route";
import { ErrorState, Loading } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { useAreaOverride } from "../autopilot/approvals/areaOverride";
import { useWatchFocus } from "../autopilot/approvals/watchFocus";
import { useRepo } from "../autopilot/approvals/AutonomyAreas";
import { useCrewPreview } from "../autopilot/approvals/useCrew";
import { HELD } from "../autopilot/approvals/copy";
import { UNAVAILABLE_REASON } from "../autopilot/review/Parts";
import { runWrite, useWrites } from "../writes/store";
import { ConfirmWrite, WriteStatus, type Ask } from "../writes/TaskWrite";
import { useTerminalWaits } from "../../../product/state/terminalWaits";
import { useConnection, useConnectionKind } from "../../../product/state/connection";
import { viewOf, only } from "./assemble";
import type { NeedsAction, NeedsItem, NeedsKind } from "./model";
import { kindChips, NeedsBar, NeedsEmpty, NeedsList, CHIP_NOTE, useNarrow, type NeedsActions } from "./NeedsYou";
import { useNeedsYou, type NeedsState } from "./useNeedsYou";
import { useSharedNeeds } from "./NeedsYouShared";

/**
 * The Needs you inbox on live data. Nothing is drawn while Crew Preview is off. Held-command Approve and Deny both run
 * inline through the held-command client (Approve requires the desktop shell's presence confirmation). A demoted area's
 * Review opens Autopilot by area and its Override… opens the page's own menu; both stay person-only. Other task/merge
 * items route to Thread or Crew Activity. Nothing here merges or reverts anything.
 */
export function NeedsYouInbox({ requestId }: { requestId?: string } = {}) {
  // A service with Crew Preview off answers 404, and so does one with no Crew routes: both read as off, and no other route is read.
  const shared = useSharedNeeds();
  const on = useCrewPreview();
  if (!on) return null;
  return shared ? <Inbox project={shared.project} state={shared.state} requestId={requestId} /> : <Alone />;
}

/** Where no shared read is mounted (the Preview route), the inbox reads for itself. */
function Alone() {
  // The same repository the Background tab reads: the first git project, or the one in the address.
  const repo = useRepo();
  const project = repo === "loading" || repo === null ? null : repo.id;
  const state = useNeedsYou(project);
  return <Inbox project={project} state={state} />;
}

function Inbox({ project, state, requestId }: { project: string | null; state: NeedsState; requestId?: string }) {
  const repo = useRepo();
  const override = useAreaOverride({ project, reload: () => { if (state.status === "ready") void state.reloadAreas(); } });
  const [filter, setFilter] = useState<NeedsKind | "all">("all");
  const [ref, narrow] = useNarrow();
  const [asking, setAsking] = useState<{ id: string; name: string; kind: Ask } | null>(null);
  const ops = useWrites((writes) => writes.ops);
  const remote = useConnection((connection) => connection.remote);
  const disconnected = useConnectionKind() !== null;
  const route = useRoute();
  const selected = route.name === "crew" ? route.repo : undefined;
  const activity = { name: "crew", tab: "activity", ...(selected ? { repo: selected } : {}) } as const;
  const ready = state.status === "ready" ? state : null;
  const items = useMemo(() => ready?.items ?? [], [ready]);
  const view = useMemo(() => viewOf(items), [items]);
  const shown = only(items, view.filters.some((one) => one.kind === filter) ? filter : "all");

  if (state.status === "loading") return <Loading label="Reading what needs you" rows={4} />;
  if (state.status === "error") return <ErrorState title="Can’t read what needs you" failure={state.failure} onRetry={state.retry} />;

  const handlers: NeedsActions = {
    act(item: NeedsItem, action: NeedsAction, anchor: HTMLElement, event?: MouseEvent<HTMLButtonElement>) {
      if (item.kind === "questions") {
        // The question was asked in the task's lead thread; the row only opens it.
        if (action.key === "open-thread" && item.thread) navigate({ name: "thread", id: item.thread });
      }
      else if (item.kind === "terminal_attention") {
        // Open terminal goes to the thread and brings the terminal forward and writes nothing; answering stays in the thread.
        if (action.key === "dismiss") state.dismiss(item.id);
        else if (item.thread) useTerminalWaits.getState().open({ threadId: item.thread, terminalId: item.ref });
      }
      else if (item.kind === "could_not_start" && action.key === "dismiss") state.dismiss(item.id);
      else if (item.kind === "could_not_start") setAsking({ id: item.ref, name: item.from, kind: "retry" });
      else if (item.kind === "could_not_stop") {
        // Stop again is the person's own cancel of the task; Open task goes to Activity.
        if (action.key === "stop-again") void runWrite("cancel", item.ref, "", state.retry);
        else navigate({ ...activity, ...(isCrewTaskId(item.ref) ? { task: item.ref } : {}) });
      }
      else if (item.kind === "manual_check") {
        navigate({ ...activity, ...(isCrewTaskId(item.ref) ? { task: item.ref } : {}) });
      }
      else if (item.kind === "merge" && action.key === "open-review") {
        navigate({ ...activity, filter: "reviewer", ...(isCrewTaskId(item.ref) ? { task: item.ref } : {}) });
      }
      else if (item.kind === "merge") {
        navigate({ ...activity, ...(isCrewTaskId(item.ref) ? { task: item.ref } : {}) });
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
        if (item.id.startsWith("watch:")) useWatchFocus.getState().ask(item.ref, item.project);
        if (item.thread) navigate({ name: "thread", id: item.thread });
        else navigate(activity);
      }
      else if (item.kind === "stopped") {
        if (item.thread) navigate({ name: "thread", id: item.thread });
        else navigate({ ...activity, ...(isCrewTaskId(item.ref) ? { task: item.ref } : {}) });
      }
      else if (action.key === "open") {
        navigate(activity);
      }
    },
    off(item, action) {
      if (disconnected && ["approve", "deny", "retry", "stop-again", "override", "dismiss"].includes(action.key)) return "Reconnect to continue";
      if (item.kind === "could_not_stop") {
        if (action.key !== "stop-again") return null;
        if (remote) return "Not available from another computer";
        return ops[item.ref]?.phase === "busy" ? "Waiting for the answer" : null;
      }
      if (item.kind === "could_not_start") {
        const op = ops[item.ref];
        if (remote) return "Not available from another computer";
        if (op?.phase === "busy") return "Waiting for the answer";
        // The service said no other engine can take it: Retry stays off and says why; Dismiss still works.
        if (action.key === "retry" && op?.kind === "retry" && op.phase === "failed" && op.code === "task_busy") return op.message;
        return null;
      }
      if (item.kind === "approval" && action.key === "approve") {
        const control = state.hold(item.ref);
        if (!control) return UNAVAILABLE_REASON;
        if (control.remote) return HELD.remote;
        if (!control.desktop) return HELD.desktopOnly;
        if (control.busy || control.asking) return "Waiting for the answer";
        if (control.closed) return control.closed === "expired" ? HELD.expired : HELD.decided;
        return null;
      }
      // A break on main has no screen in this app yet to open.
      if (action.key !== "deny") return item.kind === "main" ? UNAVAILABLE_REASON : null;
      const control = state.hold(item.ref);
      if (!control) return UNAVAILABLE_REASON;
      if (control.busy) return "Waiting for the answer";
      if (control.closed) return control.closed === "expired" ? HELD.expired : HELD.decided;
      return control.remote ? HELD.remote : null;
    },
    answer(item, reply) {
      if (disconnected || !item.questionId) return Promise.resolve(false);
      return state.answer(item.questionId, reply);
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
    if (item.kind !== "approval") return [];
    const control = state.hold(item.ref);
    const message = control?.error ?? (control?.refused ? `${HELD.refused} ${HELD.refusedNote}` : null);
    return message ? [{ id: item.id, message }] : [];
  });

  return (
    <section ref={ref} className="ny-root" aria-label="Needs you">
      {items.length === 0 && state.partial.length === 0 ? (
        <NeedsEmpty title="Nothing needs you" action={<Button small onClick={() => navigate(activity)}>View activity</Button>}>
          When something needs you, it appears here.
        </NeedsEmpty>
      ) : (
        <>
          <NeedsBar<NeedsKind | "all"> chips={kindChips(view, items.length)} active={view.filters.some((one) => one.kind === filter) ? filter : "all"} onPick={setFilter} rule={CHIP_NOTE} />
          <NeedsList items={shown} requestId={requestId} narrow={narrow} handlers={handlers} errors={state.partial} onRetry={state.retry} />
          {shown.some((item) => item.id.startsWith("twice:")) ? (
            <p className="ny-note">Resumed tasks are running again; see Activity.</p>
          ) : null}
          {items.filter((item) => item.kind === "could_not_start" || item.kind === "could_not_stop").map((item) => <WriteStatus key={item.id} id={item.ref} op={ops[item.ref]} />)}
          {errors.map((one) => <p key={one.id} className="ny-note" role="alert">{one.message}</p>)}
          {state.noticeFailure ? <p className="ny-note" role="alert">{state.noticeFailure.message}</p> : null}
          {state.dismissFailure ? <p className="ny-note" role="alert">{state.dismissFailure.message}</p> : null}
        </>
      )}
      {repo !== "loading" && repo?.several ? <p className="ny-note">Autonomy shows {repo.name} only.</p> : null}
      {asking && !disconnected && items.some((item) => item.ref === asking.id) ? (
        <ConfirmWrite
          kind={asking.kind}
          name={asking.name}
          onClose={() => setAsking(null)}
          onConfirm={(reason) => {
            setAsking(null);
            void runWrite(asking.kind === "retry" ? "retry" : "cancel", asking.id, reason, state.retry);
          }}
        />
      ) : null}
      {override.node}
    </section>
  );
}
