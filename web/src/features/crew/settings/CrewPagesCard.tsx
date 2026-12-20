import { routeHref, type CrewSettingsPage as CrewSettingsPageId } from "../../../product/state/route";
import { useVisibleProjects } from "../../../product/state/workspace";
import { LinkButton } from "../../../ui/controls";
import "./crewPagesCard.css";

/** The active Crew Settings pages, in the order the Crew pages card draws them (#3801, frames crew-settings-pages and crew-settings-pages-narrow). */
const CREW_PAGE_ROWS: readonly { page: CrewSettingsPageId; title: string; description: string }[] = [
  { page: "areas", title: "Autopilot by area", description: "Where each area sits now, its ceiling, and what the merge record says." },
  { page: "thresholds", title: "Thresholds", description: "The window, merges and reverts that let an area earn Full or drop to On." },
  { page: "capacity", title: "Review capacity", description: "How many changes can wait for your review before Crew slows new starts." },
  { page: "coverage", title: "Review coverage", description: "Which changes the review lanes covered, and where the gaps are." },
  { page: "escapes", title: "Escapes", description: "Confirmed reverts and post-merge bugs, why they got through, and checks from them." },
  { page: "possible", title: "Possible escapes", description: "Reverts and post-merge bugs waiting for you to confirm or dismiss." },
  { page: "escape-dashboard", title: "Escape report", description: "Merges, escapes, reverts and gaps by week, engine, area and lane." },
  { page: "lessons", title: "Lessons", description: "What Crew learned on this device from failures, escapes and your corrections." },
];

/** The selected project, or at All projects the first git repository for area rows and the first visible project for the rest. */
export function CrewPagesCard({ projectId }: { projectId: string | null }) {
  const visibleProjects = useVisibleProjects();
  const repoFor = (page: CrewSettingsPageId): string | undefined => {
    if (projectId) return projectId;
    const visible = visibleProjects ?? [];
    if (page === "areas" || page === "thresholds") return visible.find((project) => project.is_git)?.id;
    return visible[0]?.id;
  };
  return (
    <section className="crew-pages-card" aria-labelledby="crew-pages-heading">
      <div className="crew-pages-head">
        <h2 id="crew-pages-heading" className="crew-pages-title">Crew pages</h2>
        <p className="crew-pages-note">Autopilot, review, escapes and lessons</p>
      </div>
      <div className="crew-pages-list">
        {CREW_PAGE_ROWS.map((row) => {
          const repo = repoFor(row.page);
          const href = routeHref({ name: "settings", section: "crew", crewPage: row.page, ...(repo ? { repo } : {}) });
          return (
            <div key={row.page} className="crew-page-row" data-crew-page={row.page}>
              <div>
                <b>{row.title}</b>
                <small>{row.description}</small>
              </div>
              <LinkButton className="crew-page-open" small href={href} aria-label={`Open ${row.title}`}>Open</LinkButton>
            </div>
          );
        })}
      </div>
    </section>
  );
}
