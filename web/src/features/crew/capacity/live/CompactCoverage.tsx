import type { Project } from "../../../../api/types";
import type { ReviewCoverage } from "../../../../generated/ReviewCoverage";
import { routeHref } from "../../../../product/state/route";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { CompactProjectFrame, ProjectChip } from "./ProjectChip";
import { count, dateOf, merges, NOT_MEASURED, share, split } from "./model";
import { useCoverage } from "./useCapacity";
import "./capacity-live.css";

function CoverageCards({ coverage, projectName }: { coverage: ReviewCoverage; projectName: string }) {
  const since = coverage.began_unix;
  if (since == null || coverage.agent_lines === 0) {
    return (
      <div className="cx-t14card">
        <b>No agent-written lines are recorded yet</b>
        <small>
          {since == null
            ? `Crew records which lines an agent wrote when it merges. Recording has not begun for ${projectName} on this device, so every merge is ${NOT_MEASURED}.`
            : `Crew records which lines an agent wrote when it merges. No merge in ${projectName} since recording began has lines to count, so there is nothing to show.`}
        </small>
        {coverage.not_measured_merges > 0 ? (
          <small>{`${merges(coverage.not_measured_merges)} ${coverage.not_measured_merges === 1 ? "is" : "are"} ${NOT_MEASURED}.`}</small>
        ) : null}
      </div>
    );
  }

  const unread = Math.max(0, coverage.agent_lines - coverage.reviewed_lines);
  const totalPct = share(unread, coverage.agent_lines);

  return (
    <>
      <div className="cx-t14card">
        <b>{`${count(coverage.agent_lines)} agent or unconfirmed lines${totalPct ? ` · ${totalPct} not read` : ""}`}</b>
        <small>
          {`${count(unread)} of ${count(coverage.agent_lines)} lines no person has read. From ${merges(coverage.merges)} since ${dateOf(since)}${coverage.not_measured_merges > 0 ? `; ${merges(coverage.not_measured_merges)} ${coverage.not_measured_merges === 1 ? "is" : "are"} ${NOT_MEASURED}` : ""}.`}
        </small>
      </div>
      <ul className="cx-cap-cards" aria-label="Coverage by area">
        {coverage.areas.map((area) => {
          const { unread: left, notInQueue } = split(area);
          const pct = share(left, area.agent_lines);
          return (
            <li className="cx-t14card" key={area.area}>
              <b>{area.area}</b>
              {area.agent_lines === 0 ? (
                <>
                  <small>{NOT_MEASURED}</small>
                  <small>{`${merges(area.not_measured_merges)} ${NOT_MEASURED}`}</small>
                </>
              ) : (
                <>
                  <small>{`${count(left)} of ${count(area.agent_lines)} not read${pct ? ` · ${pct}` : ""}`}</small>
                  <small>{`Reviewed ${count(area.reviewed_lines)} · In your queue ${count(area.in_queue_lines)} · Not in a queue ${count(notInQueue)}`}</small>
                  <small>{`${merges(area.merges)}${area.not_measured_merges > 0 ? ` · ${merges(area.not_measured_merges)} ${NOT_MEASURED}` : ""}`}</small>
                </>
              )}
            </li>
          );
        })}
      </ul>
    </>
  );
}

function CompactCoverageBody({
  project,
  projects,
  onPick,
}: {
  project: Project;
  projects: readonly Project[];
  onPick(id: string): void;
}) {
  const read = useCoverage(project.id);

  return (
    <section className="cx-cov-panel" aria-label="Review coverage">
      <div className="cx-t10hd">
        <b>Review coverage</b>
        <span className="cx-rtag cx-lo">This device only</span>
        {projects.length > 1 ? (
          <span className="cx-t10sp">
            <ProjectChip name={project.name} projects={projects} current={project.id} onPick={onPick} />
          </span>
        ) : null}
      </div>

      {read.status === "loading" ? (
        <Loading label="Reading review coverage" rows={3} />
      ) : read.status === "error" ? (
        <ErrorState
          compact
          title="Couldn’t read the provenance notes"
          failure={read.error}
          onRetry={() => void read.reload()}
        />
      ) : (
        <>
          <CoverageCards coverage={read.data} projectName={project.name} />
          <a
            className="cx-ghost"
            style={{ alignSelf: "flex-start" }}
            href={routeHref({ name: "settings", section: "crew", crewPage: "coverage", repo: project.id })}
          >
            Open in Crew
          </a>
        </>
      )}
    </section>
  );
}

/**
 * The compact read-only Review coverage panel (`capacity-coverage-narrow-panel`): one project's total card and per-area
 * cards without the engine table, 6-column area table, or file drill-down.
 */
export function CompactCoverage({
  initial,
  onProjectChange,
}: {
  initial?: string;
  onProjectChange?: (id: string) => void;
}) {
  return (
    <CompactProjectFrame initial={initial} onProjectChange={onProjectChange}>
      {({ project, projects, onPick }) => (
        <CompactCoverageBody key={project.id} project={project} projects={projects} onPick={onPick} />
      )}
    </CompactProjectFrame>
  );
}
