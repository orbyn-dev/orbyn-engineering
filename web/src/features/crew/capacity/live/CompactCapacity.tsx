import type { Project } from "../../../../api/types";
import type { AutopilotReviewItem } from "../../../../generated/AutopilotReviewItem";
import type { CapacityState } from "../../../../generated/CapacityState";
import { useAsync } from "../../../../lib/useAsync";
import { routeHref } from "../../../../product/state/route";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { capacityBannerOf } from "../../autopilot/review/capacityBannerModel";
import { formatWhen, proofPhrases } from "../../autopilot/review/liveQueue";
import { needsApi } from "../../needsyou/api";
import { CompactProjectFrame, ProjectChip } from "./ProjectChip";
import { changes, count } from "./model";
import { useCapacityState } from "./useCapacity";
import "./capacity-live.css";

interface CapacitySummary {
  title: string;
  chip: string;
  chipClass: string;
  body: string;
  extra?: string;
}

const limitRelation = (waiting: number, limit: number) => (waiting > limit ? "over" : waiting === limit ? "at" : "under");

function summarizeCapacity(state: CapacityState): CapacitySummary {
  if (state.paused != null) {
    const heldWaiting = state.held.filter((row) => row.state === "held").length;
    return {
      title: "New low-priority starts are paused",
      chip: "Paused",
      chipClass: "cx-apchip cx-dim",
      body: `Your review queue is over its limit: ${changes(state.paused.waiting)} ${state.paused.waiting === 1 ? "is" : "are"} waiting, your limit is ${count(state.paused.limit)}. Running work, tasks you start and High-priority work carry on.`,
      ...(heldWaiting > 0
        ? { extra: `${count(heldWaiting)} paused ${heldWaiting === 1 ? "start is" : "starts are"} waiting for queue space.` }
        : {}),
    };
  }
  const banner = capacityBannerOf(state);
  if (banner?.kind === "resumed") {
    return {
      title: "New low-priority starts have resumed",
      chip: "Active",
      chipClass: "cx-apchip",
      body: `${changes(banner.waiting)} ${banner.waiting === 1 ? "is" : "are"} waiting, ${limitRelation(banner.waiting, banner.limit)} your limit of ${count(banner.limit)}. ${count(banner.began)} paused ${banner.began === 1 ? "task" : "tasks"} began.`,
    };
  }
  if (!state.pause_enabled) {
    const limitPhrase = state.settings_saved
      ? `is ${count(state.limit)}`
      : `default is ${count(state.limit)} (not saved yet)`;
    return {
      title: "Pausing is off",
      chip: "Off",
      chipClass: "cx-apchip cx-dim",
      body: `${changes(state.waiting)} ${state.waiting === 1 ? "is" : "are"} waiting; limit ${limitPhrase}. Crew does not pause new low-priority starts until you turn pausing on.`,
    };
  }
  return {
    title: "Within your review limit",
    chip: "Active",
    chipClass: "cx-apchip",
    body: `${changes(state.waiting)} ${state.waiting === 1 ? "is" : "are"} waiting, ${limitRelation(state.waiting, state.limit)} your limit of ${count(state.limit)}.`,
  };
}

function dueLabel(item: AutopilotReviewItem): string | null {
  if (item.overdue) return "Overdue";
  if (typeof item.due_unix === "number") return `Review by ${formatWhen(item.due_unix)}`;
  return null;
}

function CompactCapacityBody({
  project,
  projects,
  onPick,
}: {
  project: Project;
  projects: readonly Project[];
  onPick(id: string): void;
}) {
  const capacityRead = useCapacityState(project.id);
  const reviewRead = useAsync("review-queue-live", (signal) => needsApi.reviewPage(signal), { keep: true });

  const waitingItems = reviewRead.status === "ready"
    ? reviewRead.data.items.filter((item) => item.review_state !== "reverted")
    : [];
  const highItems = waitingItems.filter((item) => item.risk === "high");
  const mediumCount = waitingItems.filter((item) => item.risk === "medium").length;

  return (
    <section className="cx-cap-panel" aria-label="Review capacity">
      <div className="cx-t10hd">
        <b>Review capacity</b>
        {projects.length > 1 ? (
          <span className="cx-t10sp">
            <ProjectChip name={project.name} projects={projects} current={project.id} onPick={onPick} />
          </span>
        ) : null}
      </div>

      {capacityRead.status === "loading" ? (
        <Loading label="Reading review capacity" rows={2} />
      ) : capacityRead.status === "error" ? (
        <ErrorState
          compact
          title="Can’t read review capacity"
          failure={capacityRead.error}
          onRetry={() => void capacityRead.reload()}
        />
      ) : (() => {
        const summary = summarizeCapacity(capacityRead.data);
        return (
          <div className="cx-t14card">
            <div className="cx-t14r">
              <b>{summary.title}</b>
              <span className={summary.chipClass}>{summary.chip}</span>
            </div>
            <small>{summary.body}</small>
            {summary.extra ? <small>{summary.extra}</small> : null}
          </div>
        );
      })()}

      {reviewRead.status === "loading" ? (
        <Loading label="Reading waiting changes" rows={2} />
      ) : reviewRead.status === "error" ? (
        <ErrorState
          compact
          title="Can’t read waiting changes"
          failure={reviewRead.error}
          onRetry={() => void reviewRead.reload()}
        />
      ) : (
        <>
          {highItems.length === 0 ? (
            <span className="cx-cap-panel-note">No High-risk changes are waiting for review.</span>
          ) : (
            <ul className="cx-cap-cards" aria-label="High waiting changes">
              {highItems.map((item) => {
                const due = dueLabel(item);
                const proof = proofPhrases(item);
                return (
                  <li key={item.task_id} className="cx-fbx cx-cap-card">
                    <div className="cx-cap-card-meta">
                      <span className="cx-aprk cx-rhi">High</span>
                      {due ? <span>{due}</span> : null}
                    </div>
                    <b>{item.candidate || item.task_id}</b>
                    {proof.length > 0 ? <small>{proof.join(" · ")}</small> : null}
                  </li>
                );
              })}
            </ul>
          )}
          {mediumCount > 0 ? (
            <span className="cx-cap-panel-note">
              {`${count(mediumCount)} more Medium ${mediumCount === 1 ? "change" : "changes"}. Open in Crew shows the whole queue.`}
            </span>
          ) : null}
        </>
      )}

      <div className="cx-cap-panel-acts">
        <a
          className="cx-ghost"
          href={routeHref({ name: "settings", section: "crew", crewPage: "capacity", repo: project.id })}
        >
          Limit settings
        </a>
        <a className="cx-ghost" href={routeHref({ name: "crew", tab: "review" })}>
          Open in Crew
        </a>
      </div>
    </section>
  );
}

/**
 * The compact read-only Review capacity panel (`capacity-narrow-panel`): one project's capacity status card and the
 * workspace's High-risk waiting changes from the Review queue, with links to settings and the full Review queue.
 */
export function CompactCapacity({
  initial,
  onProjectChange,
}: {
  initial?: string;
  onProjectChange?: (id: string) => void;
}) {
  return (
    <CompactProjectFrame initial={initial} onProjectChange={onProjectChange}>
      {({ project, projects, onPick }) => (
        <CompactCapacityBody key={project.id} project={project} projects={projects} onPick={onPick} />
      )}
    </CompactProjectFrame>
  );
}
