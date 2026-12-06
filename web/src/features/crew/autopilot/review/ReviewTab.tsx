import { useCallback, useMemo, useState } from "react";
import "../../shared/design.css";
import "./review.css";
import { routeHref, useRoute, type CrewReviewView } from "../../../../product/state/route";
import { useAsync } from "../../../../lib/useAsync";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { useCapacityState } from "../../capacity/live/useCapacity";
import { LiveDashboard } from "../../dashboard/LiveDashboard";
import { needsApi } from "../../needsyou/api";
import { useRepo } from "../approvals/AutonomyAreas";
import { CapacityBanner } from "./CapacityBanner";
import { BackgroundReviewSection } from "./BackgroundReviewSection";
import { DigestView } from "./DigestView";
import { queueOf } from "./liveQueue";
import { MergeQueueView } from "./MergeQueueView";
import { EmptyState } from "./Parts";
import { PromotedAreaBanners } from "./PromotedAreaBanners";
import type { AutopilotReviewQueue } from "../../../../generated/AutopilotReviewQueue";
import type { AutopilotWatch } from "../../../../generated/AutopilotWatch";
import type { QueueData, QueueEntry } from "./model";
import { ReviewQueue } from "./ReviewQueue";
import { useReviewActions } from "./useReviewActions";
import { WatchSection } from "./WatchSection";

/**
 * The capacity banner above the queue, read on its own: while the read is on its way or after it failed, the queue is not held back
 * and nothing of it changes. It never writes.
 */
function CapacityNotice({ project, onOpenOldest }: { project: string; onOpenOldest?: () => void }) {
  const read = useCapacityState(project);
  if (read.status !== "ready") return null;
  return <CapacityBanner state={read.data} onOpenOldest={onOpenOldest} />;
}

/**
 * The sub-views of the Review tab, in the designs' order: "20. Review queue" names the row and draws it as Review queue · N, Merge
 * queue · N, Digest, Trust, Dashboard and Background. Four are drawn and built: the Review queue (the live tab), the Merge queue
 * (`mergequeue-main`, `mergequeue-removed`, `mergequeue-empty`), the Digest (`digest-daily`, `digest-empty`) and the Dashboard
 * ("23. Dashboard", `dash-*`). Background names no frame of its own — the `background-*` frames draw the Crew Background tab, which
 * the tab strip already holds. The designs do draw Trust (`trust-scores`, `trust-reviewers`, `trust-low-sample`, `trust-crew-vs-solo`);
 * it has no row only because the three reads behind it are missing — rework (the rate holds merges and reverts only), per-finding
 * reviewer precision and solo runs — and `GET /api/crew/trust` is the only crew trust read. So the row draws no entry for
 * either rather than a shell with numbers the read cannot back.
 * Each is an address of its own, so a sub-view is linkable and a reload keeps it. The row is a labelled nav of ordinary links, not a
 * tab widget: each swaps the route, so there is no tabpanel to own and no arrow keys to answer, and the address in view is named
 * with `aria-current`.
 */
const VIEWS: { view: CrewReviewView | undefined; label: string }[] = [
  { view: undefined, label: "Review queue" },
  { view: "merge-queue", label: "Merge queue" },
  { view: "digest", label: "Digest" },
  { view: "dashboard", label: "Dashboard" },
];

/** `repo` and `days` are what the address names; the Dashboard link keeps them, so choosing the view already open does not drop them. */
function ReviewViews({ view, repo, days }: { view: CrewReviewView | undefined; repo: string | undefined; days: 30 | 60 | 90 | undefined }) {
  return (
    <div style={{ display: "flex" }}>
      <nav className="cx-cwseg" aria-label="Review views">
        {VIEWS.map((entry) => {
          const current = view === entry.view;
          return (
            <a
              key={entry.label}
              aria-current={current ? "page" : undefined}
              className={current ? "cx-on" : ""}
              href={routeHref({
                name: "crew",
                tab: "review",
                ...(entry.view === undefined ? {} : { view: entry.view }),
                ...(entry.view === "dashboard" && repo !== undefined ? { repo } : {}),
                ...(entry.view === "dashboard" && days !== undefined ? { days } : {}),
              })}
            >
              {entry.label}
            </a>
          );
        })}
      </nav>
    </div>
  );
}

/**
 * The after-merge Review queue on the service's own read (the Crew tab "Review"). A merge has no page of its own in the app yet, so a
 * title is text; Looks good, Comment and Revert answer on the service's routes (`review-comment`, `review-revert`,
 * `review-revert-dependents`), read the queue again once answered and name a refusal.
 */
function ReviewQueueView() {
  const read = useAsync("review-queue-live", (signal) => needsApi.reviewPage(signal), { keep: true });
  const [flakyIds, setFlakyIds] = useState<ReadonlySet<string>>(new Set());
  const onWatch = useCallback((watch: AutopilotWatch) => {
    const next = new Set(watch.rows.filter((row) => row.flaky).map((row) => row.task_id));
    setFlakyIds((prev) => (prev.size === next.size && [...prev].every((id) => next.has(id)) ? prev : next));
  }, []);
  const data = useMemo(() => {
    if (read.status !== "ready") return null;
    const base = queueOf(read.data.items);
    if (flakyIds.size === 0) return base;
    return { ...base, entries: base.entries.map((entry) => (flakyIds.has(entry.id) ? { ...entry, flaky: true } : entry)) };
  }, [read, flakyIds]);
  const repo = useRepo();
  const actions = useReviewActions(() => read.reload());
  // The result line and the open dialog sit at fixed positions whatever the read says: a failed read and its retry never unmount the
  // dialog or its draft, and an answer's result (a refusal too) stays on screen beside a queue that could not be read again.
  return (
    <>
      {actions.note}
      <ReviewQueueBody read={read} data={data} repo={repo} actions={actions} onWatch={onWatch} />
      {actions.dialogs}
    </>
  );
}

function oldestWaitingTaskId(data: QueueData | null): string | undefined {
  if (!data) return undefined;
  let oldest: QueueEntry | undefined;
  for (const entry of data.entries) {
    if (entry.state === "reverted") continue;
    if (!oldest) {
      oldest = entry;
      continue;
    }
    const a = entry.mergedUnix ?? Number.MAX_SAFE_INTEGER;
    const b = oldest.mergedUnix ?? Number.MAX_SAFE_INTEGER;
    if (a < b) oldest = entry;
  }
  return oldest?.id;
}

function ReviewQueueBody({
  read,
  data,
  repo,
  actions,
  onWatch,
}: {
  read: ReturnType<typeof useAsync<AutopilotReviewQueue>>;
  data: QueueData | null;
  repo: ReturnType<typeof useRepo>;
  actions: ReturnType<typeof useReviewActions>;
  onWatch: (watch: AutopilotWatch) => void;
}) {
  const [focusRequest, setFocusRequest] = useState<{ id: string; seq: number } | null>(null);
  if (read.status === "loading") return <Loading label="Reading the Review queue" rows={4} />;
  if (read.status === "error") return <ErrorState title="Can’t read the Review queue" failure={read.error} onRetry={() => void read.reload()} />;
  const elsewhere = read.data.waiting_elsewhere?.reduce((sum, row) => sum + (Number.isFinite(row.count) && row.count > 0 ? Math.floor(row.count) : 0), 0) ?? 0;
  const watch = (
    <>
      <WatchSection refresh={actions.answers} onWatch={onWatch} />
    </>
  );
  const line =
    elsewhere > 0 ? (
      <p className="crew-health" data-testid="waiting-elsewhere">
        {elsewhere} more {elsewhere === 1 ? "waits" : "wait"} for you in <a href={routeHref({ name: "crew", tab: "inbox" })}>the Inbox</a>
      </p>
    ) : null;
  const oldestId = oldestWaitingTaskId(data);
  const onOpenOldest = oldestId ? () => setFocusRequest((prev) => ({ id: oldestId, seq: (prev?.seq ?? 0) + 1 })) : undefined;
  const notice = repo === "loading" || repo === null ? null : <CapacityNotice project={repo.id} onOpenOldest={onOpenOldest} />;
  const promoted = <PromotedAreaBanners promoted={read.data.promoted_areas} />;
  const backgroundRuns = read.data.background_runs ?? [];
  const background = <BackgroundReviewSection runs={backgroundRuns} total={read.data.background_total} />;
  if (!data || data.entries.length === 0) {
    return (
      <>
        {watch}
        {line}
        {notice}
        {promoted}
        {background}
        {backgroundRuns.length === 0 ? (
          <EmptyState heading="Nothing to review" text="Every change that reached main has been looked at. When Crew merges the next one it appears here, ranked by risk, with its proof and what wasn’t verified." />
        ) : null}
      </>
    );
  }
  return (
    <>
      {watch}
      {line}
      {notice}
      {promoted}
      <ReviewQueue data={data} onAnswer={actions.onAnswer} onLooksGood={actions.onLooksGood} onProposeCheck={actions.onProposeCheck} answering={actions.pending} focusRequest={focusRequest} />
      {background}
    </>
  );
}

/**
 * The Crew tab "Review": the tab's own sub-view row, then the Review queue (the live tab), or the sub-view the address names — the
 * Merge queue, the Digest, or the Dashboard (`#/crew/review/dashboard`, Crew Designs "23. Dashboard", which draws it inside this
 * tab). The Dashboard is the same built page Settings › Crew used to hold; `repo` is the project an old address names, and it falls
 * back to the person's choice.
 */
export function ReviewTab() {
  const route = useRoute();
  const view = route.name === "crew" ? route.view : undefined;
  const repo = route.name === "crew" ? route.repo : undefined;
  const days = route.name === "crew" ? route.days : undefined;
  return (
    <>
      <ReviewViews view={view} repo={repo} days={days} />
      <ReviewView view={view} repo={repo} days={days} />
    </>
  );
}

function ReviewView({ view, repo, days }: { view: CrewReviewView | undefined; repo: string | undefined; days: 30 | 60 | 90 | undefined }) {
  if (view === "merge-queue") return <MergeQueueView />;
  if (view === "digest") return <DigestView />;
  if (view === "dashboard") return <LiveDashboard wanted={repo} wantedDays={days} />;
  return <ReviewQueueView />;
}
