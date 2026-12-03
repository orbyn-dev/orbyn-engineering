import { useMemo } from "react";
import { routeHref, useRoute, type CrewReviewView } from "../../../../product/state/route";
import { useAsync } from "../../../../lib/useAsync";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { useCapacityState } from "../../capacity/live/useCapacity";
import { LiveDashboard } from "../../dashboard/LiveDashboard";
import { needsApi } from "../../needsyou/api";
import { useRepo } from "../approvals/AutonomyAreas";
import { CapacityBanner } from "./CapacityBanner";
import { queueOf } from "./liveQueue";
import { EmptyState } from "./Parts";
import { ReviewQueue } from "./ReviewQueue";
import { WatchSection } from "./WatchSection";

/**
 * The capacity banner above the queue, read on its own: while the read is on its way or after it failed, the queue is not held back
 * and nothing of it changes. It never writes.
 */
function CapacityNotice({ project }: { project: string }) {
  const read = useCapacityState(project);
  if (read.status !== "ready") return null;
  return <CapacityBanner state={read.data} />;
}

/**
 * The sub-views of the Review tab, in the designs' order (Crew Designs "20. Review queue" names the row; "23. Dashboard" draws its
 * Dashboard sub-view). Only the Review queue and the Dashboard are built: the Merge queue, Digest, Trust and Background sub-views the
 * designs also draw are not drawn by the app yet, so the row holds no entry for them. Each is an address of its own, so a sub-view is
 * linkable and a reload keeps it. The row is a labelled nav of ordinary links, not a tab widget: each swaps the route, so there is no
 * tabpanel to own and no arrow keys to answer, and the address in view is named with `aria-current`.
 */
const VIEWS: { view: CrewReviewView | undefined; label: string }[] = [
  { view: undefined, label: "Review queue" },
  { view: "dashboard", label: "Dashboard" },
];

/** `repo` is the project the address names; the Dashboard link keeps it, so choosing the view already open does not drop it. */
function ReviewViews({ view, repo }: { view: CrewReviewView | undefined; repo: string | undefined }) {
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
              href={routeHref({ name: "crew", tab: "review", ...(entry.view === undefined ? {} : { view: entry.view }), ...(entry.view === "dashboard" && repo !== undefined ? { repo } : {}) })}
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
 * The after-merge Review queue on the service's own read (the Crew tab "Review"). Read-only for now: a merge has no page of its own in
 * the app yet, so a title is text and Looks good, Comment and Revert keep the "not connected" mark the preview screens use.
 */
function ReviewQueueView() {
  const read = useAsync("review-queue-live", (signal) => needsApi.reviewPage(signal), { keep: true });
  const data = useMemo(() => (read.status === "ready" ? queueOf(read.data.items) : null), [read]);
  const repo = useRepo();
  if (read.status === "loading") return <Loading label="Reading the Review queue" rows={4} />;
  if (read.status === "error") return <ErrorState title="Can’t read the Review queue" failure={read.error} onRetry={() => void read.reload()} />;
  const elsewhere = read.data.waiting_elsewhere?.reduce((sum, row) => sum + (Number.isFinite(row.count) && row.count > 0 ? Math.floor(row.count) : 0), 0) ?? 0;
  const watch = <WatchSection />;
  const line =
    elsewhere > 0 ? (
      <p className="crew-health" data-testid="waiting-elsewhere">
        {elsewhere} more {elsewhere === 1 ? "waits" : "wait"} for you in <a href={routeHref({ name: "crew", tab: "inbox" })}>the Inbox</a>
      </p>
    ) : null;
  const notice = repo === "loading" || repo === null ? null : <CapacityNotice project={repo.id} />;
  if (!data || data.entries.length === 0) {
    return (
      <>
        {watch}
        {line}
        {notice}
        <EmptyState heading="Nothing to review" text="Every change that reached main has been looked at. When Crew merges the next one it appears here, ranked by risk, with its proof and what wasn’t verified." />
      </>
    );
  }
  return (
    <>
      {watch}
      {line}
      {notice}
      <ReviewQueue data={data} />
    </>
  );
}

/**
 * The Crew tab "Review", which is where the designs put the dashboard: the tab's own sub-view row, then the Review queue, or the
 * Dashboard sub-view (`#/crew/review/dashboard`, Crew Designs "23. Dashboard", which draws it inside this tab). The Dashboard is the
 * same built page Settings › Crew used to hold; `repo` is the project an old address names, and it falls back to the person's choice.
 */
export function ReviewTab() {
  const route = useRoute();
  const view = route.name === "crew" ? route.view : undefined;
  const repo = route.name === "crew" ? route.repo : undefined;
  return (
    <>
      <ReviewViews view={view} repo={repo} />
      {view === "dashboard" ? <LiveDashboard wanted={repo} /> : <ReviewQueueView />}
    </>
  );
}
