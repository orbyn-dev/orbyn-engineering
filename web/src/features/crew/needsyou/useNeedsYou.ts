import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AWAKE, useRefreshOn } from "../../../lib/dataRefresh";
import { threadDecisions } from "./decisions/threadDecisions";
import { ApiFailure } from "../../../api/client";
import { serviceUrl } from "../../../api/origin";
import { sameJson, useAsync, toFailure } from "../../../lib/useAsync";
import { useNow } from "../../../lib/useNow";
import { useConnection } from "../../../product/state/connection";
import { stepWatchApi } from "../stepWatch/api";
import { useTerminalWaits } from "../../../product/state/terminalWaits";
import { useWorkspace } from "../../../product/state/workspace";
import { crewApi } from "../autopilot/approvals/api";
import { useHeldCommands, type HoldControl } from "../autopilot/approvals/held";
import type { AutopilotAreaRow } from "../../../generated/AutopilotAreaRow";
import type { AutopilotAreas } from "../../../generated/AutopilotAreas";
import { autonomyItems, backgroundItems, couldNotStartItems, couldNotStartNeedsSummaryItems, couldNotStopItems, heldItems, lowDiskNeedsItems, mainItems, manualCheckItems, mergeGateItems, mergeWaitItems, questionItems, projectInbox, rank, repairProposalItems, secondEngineItems, terminalAttentionItems, tripwireItems, watchItems, workerStoppedTwiceItems } from "./assemble";
import { useSecondEngineNotices } from "./secondEngines";
import { needsApi } from "./api";
import type { NeedsItem } from "./model";
import { invalidateHeldCache, invalidateNeedsYouSnapshot, registerNeedsYouSubscriber, startVisibilityPoll } from "./poll/coordinator";

/** How often the inbox reads its routes again while the window is shown. Held commands refresh on their own timer. */
export const NEEDS_REFRESH_MS = 30_000;

const refreshListeners = new Set<() => void>();

/** Triggers an immediate quiet refresh of the shared Needs-you inbox and sidebar badge. */
export function refreshNeedsYou(): void {
  for (const listener of refreshListeners) listener();
}

/** No repository to read the areas of: the read resolves empty, so a repo-less service is not a failed source. */
const NO_AREAS: AutopilotAreas = { project: "", ceiling: "full", as_of: 0, enforced: true, total: 0, rows: [] };
const NO_AREA_ROWS: AutopilotAreaRow[] = [];

/** The areas read carries its read time; only the rows, mode and totals are the inbox's data. */
export const sameAreas = (previous: AutopilotAreas, next: AutopilotAreas) =>
  previous.project === next.project && previous.ceiling === next.ceiling && previous.enforced === next.enforced
  && previous.total === next.total && sameJson(previous.rows, next.rows);

/** Keeps the last state object while every field is unchanged, so a parent re-render does not recreate the shared context value. */
function sameFields(previous: NeedsState, next: NeedsState): boolean {
  const before = previous as unknown as Record<string, unknown>;
  const after = next as unknown as Record<string, unknown>;
  const keys = Object.keys(after);
  return keys.length === Object.keys(before).length && keys.every((key) => Object.is(before[key], after[key]));
}

/**
 * "Autonomy row dismissed" is client-side only for the rows no route carries.
 * Every row of the shared needs-you field (a trip wire stop, a stopped-twice task, a task that could not start) dismisses through `needsApi.dismissNeedsYou` and
 * falls back to the local hide only when the service has no such route. A local dismissal changes nothing on the service and is not
 * shared with other windows or devices.
 */
const DISMISSED_KEY = "orbyn.needsyou.dismissedStops";
const DISMISSED_AUTONOMY_KEY = "orbyn.needsyou.dismissedAutonomy";

/** The service this window reaches: an id is scoped to it, so another service, or a remote host, never hides this one's rows. */
const scope = () => {
  try {
    return new URL(serviceUrl("/"), window.location.href).origin;
  } catch {
    return window.location.origin;
  }
};
// The scope is the service origin. A desktop service that restarts on another port is another origin, so its dismissed rows come back:
// that fails safe (a row shows again, none is hidden). Pruning drops the old entries on the next load.
const dismissKey = (id: string) => `${scope()}|${id}`;

function readDismissed(key: string): Set<string> {
  try {
    const list: unknown = JSON.parse(window.localStorage.getItem(key) ?? "[]");
    return new Set(Array.isArray(list) ? list.filter((one): one is string => typeof one === "string") : []);
  } catch {
    return new Set();
  }
}

function writeDismissed(key: string, ids: ReadonlySet<string>): void {
  try {
    window.localStorage.setItem(key, JSON.stringify([...ids]));
  } catch {
    // Storage is off: the row is hidden until the window is closed.
  }
}

export type NeedsState =
  | { status: "loading" }
  | { status: "error"; failure: ApiFailure; checkedAt?: number; retry(): void }
  | { status: "ready"; globalCount?: number; checkedAt?: number; checking?: boolean; refusedStale?: boolean; sharedStale?: boolean; items: NeedsItem[]; hold(id: string): HoldControl | null; partial: string[]; noticeFailure: ApiFailure | null; dismissFailure: ApiFailure | null; answering: Record<string, { busy: boolean; error: string | null }>; answer(questionId: string, reply: string): Promise<boolean>; retry(): void; reloadAreas(): void; dismiss(id: string): void; areas: AutopilotAreaRow[] };

const NO_HOLD = () => null;
const NO_ANSWER = async () => false;
const NO_OP = () => undefined;
const NO_ANSWERING: Record<string, { busy: boolean; error: string | null }> = {};

const watchedStepItems = (remote: boolean, watches: Awaited<ReturnType<typeof stepWatchApi.needs>> | null | undefined): NeedsItem[] =>
  !remote && watches
    ? watches.filter((watch) => watch.needs_you).map((watch): NeedsItem => ({
        id: `step-watch:${watch.id}`, kind: "background", title: `Watched checks for PR #${watch.number}`,
        from: watch.device, ref: watch.id, thread: watch.thread_id, project: watch.project_id, stepWatch: watch,
        since: Date.parse(watch.failed_at ?? watch.updated_at) || null, risk: null, undo: null, cost: null, actions: [],
      }))
    : [];

/** Lightweight badge read for Shell root: fetches `/api/crew/needs-you`, step-watches, and second-engine notices while skipping heavy Inbox reads. */
export function useNeedsYouSummary(): NeedsState {
  const [dismissed] = useState(() => readDismissed(DISMISSED_KEY));
  const shared = useAsync("needs-shared-summary", (signal) => needsApi.sharedWaiting(signal, { watchNames: false }), { equal: sameJson });
  const remote = useConnection((state) => state.remote);
  const watched = useAsync(`needs-step-watches:${remote}`, (signal) => (remote ? Promise.resolve([]) : stepWatchApi.needs(signal)), { equal: sameJson });
  const notices = useSecondEngineNotices();
  const terminalWaits = useTerminalWaits((state) => state.waits);
  const threads = useWorkspace((state) => state.threads);
  const approvals = useWorkspace((state) => state.approvals);
  const [checkedAt, setCheckedAt] = useState<number>();
  const clock = useNow(terminalWaits.length > 0, NEEDS_REFRESH_MS);
  const { refreshQuietly: quietShared, reload: reloadShared, status: sharedStatus, refreshing: sharedRefreshing, error: sharedError, data: sharedData } = shared;
  const { refreshQuietly: quietWatched, reload: reloadWatched } = watched;
  const { refreshQuietly: quietNotices, reload: reloadNotices } = notices;

  useEffect(() => {
    const refreshNow = () => Promise.allSettled([quietWatched(), quietShared(), quietNotices()]);
    const unregister = registerNeedsYouSubscriber();
    const stopPoll = startVisibilityPoll(NEEDS_REFRESH_MS, refreshNow);
    const onManual = () => { void refreshNow(); };
    refreshListeners.add(onManual);
    return () => { stopPoll(); unregister(); refreshListeners.delete(onManual); };
  }, [quietWatched, quietShared, quietNotices]);

  const retry = useCallback(() => {
    invalidateNeedsYouSnapshot();
    if (useWorkspace.getState().approvals.error) void useWorkspace.getState().refreshApprovals();
    if (watched.status !== "loading" && !watched.refreshing) void reloadWatched();
    if (sharedStatus !== "loading" && !sharedRefreshing) void reloadShared();
    if (notices.status !== "loading" && !notices.refreshing) void reloadNotices();
  }, [notices.refreshing, notices.status, reloadNotices, reloadShared, reloadWatched, sharedRefreshing, sharedStatus, watched.refreshing, watched.status]);
  const rehydrate = useCallback(() => { invalidateNeedsYouSnapshot(); void quietWatched(); void quietShared(); void quietNotices(); }, [quietNotices, quietShared, quietWatched]);
  useRefreshOn((what) => what === AWAKE || what === "crew" || what.startsWith("crew:") || what === "approvals", rehydrate);

  const items = useMemo(() => {
    const ranked = rank([
      ...watchedStepItems(remote, watched.data),
      ...(sharedData ? tripwireItems(sharedData.stops, undefined, { inARow: 0, inARun: 0 }) : []),
      ...(sharedData ? workerStoppedTwiceItems(sharedData.twice).filter((one) => !dismissed.has(dismissKey(one.id))) : []),
      ...(sharedData ? couldNotStartNeedsSummaryItems(sharedData.couldNotStart).filter((one) => !dismissed.has(dismissKey(one.id))) : []),
      ...(sharedData ? lowDiskNeedsItems(sharedData.couldNotStart).filter((one) => !one.dismissible || !dismissed.has(dismissKey(one.id))) : []),
      ...(sharedData ? couldNotStopItems(sharedData.stopped) : []),
      ...(sharedData ? mergeGateItems(sharedData.gate) : []),
      ...(sharedData ? mergeWaitItems(sharedData.review, []) : []),
      ...(sharedData ? questionItems(sharedData.questions) : []),
      ...(sharedData ? manualCheckItems(sharedData.manual) : []),
      ...(sharedData ? repairProposalItems(sharedData.repairs) : []),
      ...(sharedData ? watchItems(sharedData.watch) : []),
      ...(sharedData?.commandApproval?.items.map((item): NeedsItem => ({
        id: `held:${item.id}`, kind: "approval", title: "Held command", risk: null, undo: null, from: "A task", cost: null,
        since: item.since ? (Date.parse(item.since) || null) : null, actions: [{ key: "approve", label: "Approve", primary: true }, { key: "deny", label: "Deny" }],
        ref: item.id, ...(item.project_id ? { project: item.project_id } : {}),
      })) ?? []),
      ...(sharedData?.backgroundReview?.items.map((item): NeedsItem => ({
        id: `background:${item.id}`, kind: "background", title: "Needs approval", risk: null, undo: null, from: "Background crew", cost: null,
        since: item.since ? (Date.parse(item.since) || null) : null, actions: [{ key: "open", label: "Open", primary: true }],
        ref: item.crew_id ?? item.id, ...(item.project_id ? { project: item.project_id } : {}),
      })) ?? []),
      ...(notices.data ? secondEngineItems(notices.data) : []),
      ...terminalAttentionItems(terminalWaits, (id) => threads[id]?.title ?? "", clock),
    ]);
    const covered = new Set(ranked.filter((item) => item.kind === "questions").map((item) => item.thread));
    const additions = threadDecisions(threads, approvals.data ?? [], covered);
    const owner = (id: string) => threads[id]?.project_id;
    return projectInbox(additions.length ? rank([...ranked, ...additions]) : ranked, null, owner);
  }, [approvals.data, clock, dismissed, notices.data, remote, sharedData, terminalWaits, threads, watched.data]);

  const { failed, partial, readCount } = useMemo(() => {
    const reads = [
      ...(!remote ? [{ name: "watched checks", failed: watched.status === "error", error: watched.error }] : []),
      ...(approvals.error ? [{ name: "Chat approvals", failed: true, error: approvals.error }] : []),
      { name: "watches and tasks that could not be stopped", failed: sharedStatus === "error", error: sharedError },
      { name: "second-engine notices", failed: notices.status === "error", error: notices.error },
    ];
    const broken = reads.filter((one) => one.failed);
    return { failed: broken, partial: broken.map((one) => one.name), readCount: reads.length };
  }, [approvals.error, notices.error, notices.status, remote, sharedError, sharedStatus, watched.error, watched.status]);

  const checking = [watched, shared, notices].some((read) => read.status === "loading" || read.refreshing);
  useEffect(() => { if (!checking) setCheckedAt(Date.now()); }, [checking]);
  let next: NeedsState;
  if (checking && !items.length && !failed.length) next = { status: "loading" };
  else if (failed.length === readCount && !items.length) next = { status: "error", failure: failed[0]!.error as ApiFailure, checkedAt, retry };
  else next = { status: "ready", checkedAt, checking, items, globalCount: items.length, hold: NO_HOLD, partial, noticeFailure: notices.failure, dismissFailure: null, answering: NO_ANSWERING, answer: NO_ANSWER, retry, reloadAreas: NO_OP, dismiss: NO_OP, areas: NO_AREA_ROWS };
  const latest = useRef<NeedsState>(next);
  if (!sameFields(latest.current, next)) latest.current = next;
  return latest.current;
}

/**
 * The inbox from the routes that exist. Mount it only while Crew Preview is on (`NeedsYouInbox` does): it reads at once. One source failing does not hide the others: the ones that read are listed, and the ones
 * that did not are named in `partial`. Autonomy is scoped to an explicit project. The global inbox
 * never chooses a repository implicitly or polls every checkout for non-blocking settings changes.
 */
export function useNeedsYou(project: string | null): NeedsState {
  // Approvals share the native confirmation flow with the command log.
  const [dismissed, setDismissed] = useState(() => readDismissed(DISMISSED_KEY));
  const [dismissedAutonomy, setDismissedAutonomy] = useState(() => readDismissed(DISMISSED_AUTONOMY_KEY));
  /** The service's answer to a shared-row dismissal that was neither a success nor a service without the route. */
  const [dismissFailure, setDismissFailure] = useState<ApiFailure | null>(null);
  const [answering, setAnswering] = useState<Record<string, { busy: boolean; error: string | null }>>({});
  const held = useHeldCommands(() => undefined, true);
  const stops = useAsync("needs-stops", (signal) => crewApi.stops(signal), { equal: sameJson });
  const review = useAsync("needs-review", (signal) => needsApi.reviewQueue(signal), { equal: sameJson });
  const background = useAsync("needs-background", (signal) => needsApi.backgroundWaiting(signal), { equal: sameJson });
  const shared = useAsync("needs-shared", (signal) => needsApi.sharedWaiting(signal), { equal: sameJson });
  const refused = useAsync("needs-could-not-start", (signal) => needsApi.couldNotStart(signal), { equal: sameJson });
  const gitProject = useWorkspace((state) => state.projects.data?.find((one) => one.id === project)?.is_git === false ? null : project);
  const areas = useAsync(`needs-areas:${gitProject ?? "none"}`, (signal) => (gitProject ? crewApi.areas(gitProject, signal) : Promise.resolve(NO_AREAS)), { equal: sameAreas });
  const remote = useConnection((state) => state.remote);
  const watched = useAsync(`needs-step-watches:${remote}`, (signal) => remote ? Promise.resolve([]) : stepWatchApi.needs(signal), { equal: sameJson });
  const notices = useSecondEngineNotices();
  // Engine consoles that wait for the person come from the window's attention store, not from a read of this hook.
  const terminalWaits = useTerminalWaits((state) => state.waits);
  const threads = useWorkspace((state) => state.threads);
  const approvals = useWorkspace((state) => state.approvals);
  const [checked, setChecked] = useState<{ at: number; project: string | null }>();
  const checkedAt = checked?.project === project ? checked.at : undefined;
  // Only terminal rows show how long it has been quiet; without one the poll causes no clock render.
  const clock = useNow(terminalWaits.length > 0, NEEDS_REFRESH_MS);
  const reloadNotices = notices.reload;
  const quietNotices = notices.refreshQuietly;
  const quietWatched = watched.refreshQuietly;
  const reloadWatched = watched.reload;
  const quietStops = stops.refreshQuietly;
  const quietReview = review.refreshQuietly;
  const quietBackground = background.refreshQuietly;
  const quietShared = shared.refreshQuietly;
  const quietRefused = refused.refreshQuietly;
  const quietAreas = areas.refreshQuietly;
  const reloadStops = stops.reload;
  const reloadReview = review.reload;
  const reloadBackground = background.reload;
  const reloadShared = shared.reload;
  const reloadRefused = refused.reload;
  const reloadAreas = areas.reload;
  const reloadHeld = held.reload;
  const quietHeld = held.refreshQuietly;
  const inFlight = useRef({ watched: false, held: false, stops: false, review: false, background: false, shared: false, refused: false, notices: false, areas: false });
  inFlight.current = {
    watched: watched.status === "loading" || watched.refreshing,
    held: held.refreshing,
    stops: stops.status === "loading" || stops.refreshing,
    review: review.status === "loading" || review.refreshing,
    background: background.status === "loading" || background.refreshing,
    shared: shared.status === "loading" || shared.refreshing,
    refused: refused.status === "loading" || refused.refreshing,
    notices: notices.status === "loading" || notices.refreshing,
    areas: areas.status === "loading" || areas.refreshing,
  };

  useEffect(() => {
    const refreshNow = () => {
      // A read the timer starts keeps the list on screen and never turns a source into an error: only a person's retry does.
      return Promise.allSettled([
        quietWatched(),
        quietStops(),
        quietReview(),
        quietBackground(),
        quietShared(),
        quietNotices(),
        quietRefused(),
        quietAreas(),
      ]);
    };
    const unregister = registerNeedsYouSubscriber();
    const stopPoll = startVisibilityPoll(NEEDS_REFRESH_MS, refreshNow);
    const onManualRefresh = () => {
      void refreshNow();
    };
    refreshListeners.add(onManualRefresh);
    return () => {
      stopPoll();
      unregister();
      refreshListeners.delete(onManualRefresh);
    };
  }, [quietWatched, quietStops, quietReview, quietBackground, quietShared, quietNotices, quietRefused, quietAreas]);

  const retry = useCallback(() => {
    setDismissFailure(null);
    invalidateHeldCache();
    invalidateNeedsYouSnapshot();
    if (useWorkspace.getState().approvals.error) void useWorkspace.getState().refreshApprovals();
    // A source already reading is left alone: its own answer covers this retry instead of aborting it and starting another.
    const busy = inFlight.current;
    if (!busy.watched) void reloadWatched();
    if (!busy.held) void reloadHeld();
    if (!busy.stops) void reloadStops();
    if (!busy.review) void reloadReview();
    if (!busy.background) void reloadBackground();
    if (!busy.shared) void reloadShared();
    if (!busy.notices) void reloadNotices();
    if (!busy.refused) void reloadRefused();
    if (!busy.areas) void reloadAreas();
  }, [reloadWatched, reloadHeld, reloadStops, reloadReview, reloadBackground, reloadShared, reloadNotices, reloadRefused, reloadAreas]);

  const rehydrate = useCallback(() => {
    invalidateHeldCache();
    invalidateNeedsYouSnapshot();
    if (useWorkspace.getState().approvals.error) void useWorkspace.getState().refreshApprovals();
    void quietHeld();
    void quietShared();
    void quietRefused();
    void quietStops();
    void quietReview();
    void quietBackground();
    void quietWatched();
    void quietNotices();
    void quietAreas();
  }, [quietHeld, quietShared, quietRefused, quietStops, quietReview, quietBackground, quietWatched, quietNotices, quietAreas]);

  useRefreshOn((what) => what === AWAKE || what === "crew" || what.startsWith("crew:") || what === "approvals", rehydrate);
  const heldRows = held.rows;
  const areaRows = areas.data?.project === gitProject ? areas.data?.rows : undefined;
  const { items, globalCount } = useMemo(() => {
    const now = Date.now();
    const refusedCardIds = new Set((refused.data ?? []).map((card) => card.id));
    const refusedShared = new Map(shared.data?.couldNotStart.items.map((item) => [item.id, item]));
    const ranked = rank([
      ...heldItems(heldRows, now),
      ...watchedStepItems(remote, watched.data),
      // A trip wire stop is a row of the field; the stops ledger only words it, and is not needed for the row to be there.
      ...(shared.data ? tripwireItems(shared.data.stops, stops.data?.recent, { inARow: stops.data?.in_a_row_limit ?? 0, inARun: stops.data?.in_a_run_limit ?? 0 }) : []),
      ...(shared.data ? workerStoppedTwiceItems(shared.data.twice).filter((one) => !dismissed.has(dismissKey(one.id))) : []),
      ...(refused.data ? couldNotStartItems(refused.data).filter((one) => !dismissed.has(dismissKey(one.id))).map((one) => {
        const sharedItem = refusedShared.get(one.ref);
        return {
          ...one,
          project: sharedItem?.project_id ?? one.project,
          ...(sharedItem?.since ? { serviceSince: sharedItem.since } : {}),
          ...(sharedItem?.version ? { serviceVersion: sharedItem.version } : {}),
        };
      }) : []),
      ...(shared.data ? lowDiskNeedsItems(shared.data.couldNotStart).filter((one) => !refusedCardIds.has(one.ref) && (!one.dismissible || !dismissed.has(dismissKey(one.id)))) : []),
      ...(shared.data ? couldNotStopItems(shared.data.stopped) : []),
      ...(shared.data ? mergeGateItems(shared.data.gate) : []),
      // A landed merge whose review waits: the field names the wait, the Review queue read names the merge.
      ...(shared.data ? mergeWaitItems(shared.data.review, review.data ?? []) : []),
      ...(shared.data ? questionItems(shared.data.questions) : []),
      ...(shared.data ? manualCheckItems(shared.data.manual) : []),
      ...(shared.data ? repairProposalItems(shared.data.repairs) : []),
      ...(review.data ? mainItems(review.data, shared.data?.review) : []),
      ...(background.data ? backgroundItems(background.data) : []),
      ...(shared.data ? watchItems(shared.data.watch) : []),
      ...(areaRows && project ? autonomyItems(areaRows, project).filter((one) => !dismissedAutonomy.has(dismissKey(one.id))) : []),
      ...(notices.data ? secondEngineItems(notices.data) : []),
      ...terminalAttentionItems(terminalWaits, (id) => threads[id]?.title ?? "", clock),
    ]);
    const covered = new Set(ranked.filter((item) => item.kind === "questions").map((item) => item.thread));
    const additions = threadDecisions(threads, approvals.data ?? [], covered);
    const owner = (id: string) => threads[id]?.project_id;
    const all = projectInbox(additions.length ? rank([...ranked, ...additions]) : ranked, null, owner);
    return {
      items: project ? projectInbox(all, project, owner) : all,
      globalCount: all.filter((item) => item.kind !== "autonomy").length,
    };
  }, [approvals.data, remote, watched.data, terminalWaits, threads, clock, heldRows, stops.data, review.data, background.data, shared.data, refused.data, notices.data, areaRows, project, dismissed, dismissedAutonomy]);
  // Keep only the dismissals whose row is still in the service's list, so the stored list cannot grow without end. The twice rows arrive
  // with the shared read: until it answers, its entries stay.
  // A could-not-start row's hide is kept in the same list, so it is pruned only once its own read has answered too.
  const twice = shared.data?.twice;
  const sharedCouldNotStart = shared.data?.couldNotStart;
  const refusedCards = refused.data;
  useEffect(() => {
    if (!twice || !refusedCards) return;
    const present = new Set([
      ...workerStoppedTwiceItems(twice),
      ...couldNotStartItems(refusedCards),
      ...(sharedCouldNotStart ? lowDiskNeedsItems(sharedCouldNotStart).filter((one) => one.dismissible) : []),
    ].map((one) => dismissKey(one.id)));
    setDismissed((now) => {
      const kept = [...now].filter((key) => present.has(key));
      if (kept.length === now.size) return now;
      writeDismissed(DISMISSED_KEY, new Set(kept));
      return new Set(kept);
    });
  }, [twice, sharedCouldNotStart, refusedCards]);
  // A dismissed demotion returns only if the area trips again (a new trip time is a new row). Only this repository's own entries are
  // pruned: another repository's stay until it is shown again.
  useEffect(() => {
    if (!project || !areaRows) return;
    const own = dismissKey(`autonomy:${project}:`);
    const present = new Set(autonomyItems(areaRows, project).map((one) => dismissKey(one.id)));
    setDismissedAutonomy((now) => {
      const kept = [...now].filter((key) => !key.startsWith(own) || present.has(key));
      if (kept.length === now.size) return now;
      writeDismissed(DISMISSED_AUTONOMY_KEY, new Set(kept));
      return new Set(kept);
    });
  }, [project, areaRows]);
  const dismissNotice = notices.dismiss;
  /** The old, browser-only hide, for a shared row when its route is absent. */
  const hideLocally = useCallback((id: string) => {
    setDismissed((now) => {
      const next = new Set(now).add(dismissKey(id));
      writeDismissed(DISMISSED_KEY, next);
      return next;
    });
  }, []);
  const dismiss = useCallback((id: string) => {
    setDismissFailure(null);
    // A waiting terminal hides on this device only; the attention store remembers it until the terminal waits again with a new id.
    if (id.startsWith("terminal:")) { useTerminalWaits.getState().dismiss(id.slice("terminal:".length)); return; }
    if (id.startsWith("second-engine:")) { dismissNotice(Number(id.slice("second-engine:".length))); return; }
    if (id.startsWith("autonomy:")) {
      setDismissedAutonomy((now) => {
        const next = new Set(now).add(dismissKey(id));
        writeDismissed(DISMISSED_AUTONOMY_KEY, next);
        return next;
      });
      return;
    }
    // A shared-read row hides on the service itself, then one reload drops it from the Inbox and the sidebar count together.
    // The row stays on screen while the call runs. A service without the route keeps the old browser-only hide.
    const item = items.find((one) => one.id === id);
    if (item?.serviceKind && item.serviceId && item.dismissible) {
      void needsApi.dismissNeedsYou(item.serviceKind, item.serviceId, {
        ...(item.serviceSince ? { expected_since: item.serviceSince } : {}),
        ...(item.serviceVersion ? { expected_version: item.serviceVersion } : {}),
      })
        .then(() => Promise.all([reloadShared(), reloadRefused()]))
        .catch((error: unknown) => {
          if (error instanceof ApiFailure && error.status === 404) {
            hideLocally(id);
            return;
          }
          if (error instanceof ApiFailure && error.status === 409) {
            invalidateNeedsYouSnapshot();
            invalidateHeldCache();
            setDismissFailure(new ApiFailure(
              error.code || "stale",
              error.message || "This request changed or was already handled. Showing the latest list.",
              409,
            ));
            void Promise.all([reloadShared(), reloadRefused(), reloadHeld()]);
            return;
          }
          setDismissFailure(toFailure(error));
        });
      return;
    }
    hideLocally(id);
  }, [dismissNotice, hideLocally, items, reloadShared, reloadRefused, reloadHeld]);

  const answer = useCallback(async (questionId: string, reply: string): Promise<boolean> => {
    setAnswering((now) => ({ ...now, [questionId]: { busy: true, error: null } }));
    try {
      await needsApi.answerNeedsYou(questionId, reply);
      await reloadShared();
      setAnswering((now) => {
        const next = { ...now };
        delete next[questionId];
        return next;
      });
      return true;
    } catch (error: unknown) {
      const failure = toFailure(error);
      if (failure.status === 409) {
        invalidateNeedsYouSnapshot();
        invalidateHeldCache();
        void Promise.all([reloadShared(), reloadHeld()]);
      }
      setAnswering((now) => ({ ...now, [questionId]: { busy: false, error: failure.message } }));
      return false;
    }
  }, [reloadShared, reloadHeld]);

  const heldControl = held.control;
  const hold = useCallback((id: string) => {
    const row = heldRows.find((one) => one.id === id);
    return row ? heldControl(row) : null;
  }, [heldRows, heldControl]);

  const { failed, partial, readCount } = useMemo(() => {
    const reads = [
      ...(!remote ? [{ name: "watched checks", failed: watched.status === "error", error: watched.error }] : []),
      ...(approvals.error ? [{ name: "Chat approvals", failed: true, error: approvals.error }] : []),
      { name: "held commands", failed: held.failure !== null, error: held.failure },
      // The stops ledger only words a trip wire row of the field, so its failure hides no row; it is still named as unread.
      { name: "stops", failed: stops.status === "error", error: stops.error },
      { name: "the Review queue", failed: review.status === "error", error: review.error },
      { name: "background crews", failed: background.status === "error", error: background.error },
      { name: "watches and tasks that could not be stopped", failed: shared.status === "error", error: shared.error },
      { name: "tasks that could not start", failed: refused.status === "error", error: refused.error },
      // Without a repository there is no areas read: it is not a source that can fail, so it never keeps a failing service looking readable.
      ...(project ? [{ name: "Autopilot areas", failed: areas.status === "error", error: areas.error }] : []),
      { name: "second-engine notices", failed: notices.status === "error", error: notices.error },
    ];
    const failed = reads.filter((one) => one.failed);
    return { failed, partial: failed.map((one) => one.name), readCount: reads.length };
  }, [approvals.error, areas.error, areas.status, background.error, background.status, held.failure, notices.error, notices.status, project, refused.error, refused.status, remote, review.error, review.status, shared.error, shared.status, stops.error, stops.status, watched.error, watched.status]);
  const checking = held.refreshing || [watched, stops, review, background, shared, refused, notices, areas]
    .some((read) => read.status === "loading" || read.refreshing);
  useEffect(() => {
    if (!checking) setChecked({ at: Date.now(), project });
  }, [checking, project]);
  let next: NeedsState;
  if (checking && !items.length && !failed.length) next = { status: "loading" };
  else if (failed.length === readCount && !items.length) next = { status: "error", failure: failed[0]!.error as ApiFailure, checkedAt, retry };
  else next = {
    status: "ready", checkedAt, checking, items, globalCount, hold, partial,
    // Failed reads retain the previous rows for context, but cannot authorize another worker write.
    refusedStale: refused.status === "error", sharedStale: shared.status === "error",
    noticeFailure: notices.failure, dismissFailure, answering, answer, retry, reloadAreas: quietAreas, dismiss, areas: areaRows ?? NO_AREA_ROWS,
  };
  const latest = useRef<NeedsState>(next);
  if (!sameFields(latest.current, next)) latest.current = next;
  return latest.current;
}
