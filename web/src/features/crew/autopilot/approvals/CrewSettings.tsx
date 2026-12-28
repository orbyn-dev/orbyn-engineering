import { ChevronLeft } from "lucide-react";
import { navigate, routeHref, useRoute, type CrewSettingsPage as CrewSettingsSubpage } from "../../../../product/state/route";
import { LiveCapacity } from "../../capacity/live/LiveCapacity";
import { LiveEscapes } from "../../escape/live/LiveEscapes";
import { AutonomyAreas } from "./AutonomyAreas";
import { LiveLessons } from "../../lessons/LiveLessons";
import { LessonAddPage } from "../../lessons/LessonAddPage";
import { LessonCardPage } from "../../lessons/LessonCardPage";
import { SkillProposalPage } from "../../lessons/proposals/SkillProposalPage";
import { CrewSettingsPage } from "../../settings/CrewSettingsPage";
import "./autopilot.css";

const CREW_SUBPAGE_TITLE: Partial<Record<CrewSettingsSubpage, string>> = {
  areas: "Autopilot by area",
  capacity: "Review capacity",
  coverage: "Review coverage",
  escapes: "Escape log",
  possible: "Possible escapes",
  "escape-dashboard": "Escape log",
  escape: "Escape detail",
  lessons: "Lessons",
  lesson: "Lesson",
  "lesson-add": "Add a lesson",
  "skill-proposal": "Skill proposal",
};

/** Settings › Crew: main Crew settings page, plus its live sub-pages (Autopilot by area, capacity, coverage, escapes and lessons). */
export function CrewSettingsSection() {
  const route = useRoute();
  const page = route.name === "settings" ? route.crewPage : undefined;
  const repo = route.name === "settings" ? route.repo : undefined;
  const id = route.name === "settings" ? route.id : undefined;
  const from = route.name === "settings" ? route.from : undefined;
  const area = route.name === "settings" ? route.area : undefined;
  if (!page) return (
    <CrewSettingsPage
      projectId={repo}
      onProjectChange={(value) => navigate({ name: "settings", section: "crew", repo: value || undefined })}
    />
  );
  const backRoute = { name: "settings" as const, section: "crew" as const, repo };
  return (
    <div className="ap-stack">
      <nav className="ap-subpage-bar" aria-label="Crew settings navigation">
        <a
          className="ap-subpage-back"
          href={routeHref(backRoute)}
          onClick={(event) => {
            if (!event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) {
              event.preventDefault();
              navigate(backRoute);
            }
          }}
        >
          <ChevronLeft size={14} aria-hidden />
          <span>Crew &amp; Bots</span>
        </a>
        <span className="ap-subpage-sep" aria-hidden>/</span>
        <span className="ap-subpage-title">{CREW_SUBPAGE_TITLE[page] ?? page}</span>
      </nav>
      {page === "areas" ? (
        <AutonomyAreas />
      ) : page === "capacity" ? (
        <LiveCapacity view="settings" initial={repo} />
      ) : page === "coverage" ? (
        <LiveCapacity view="coverage" initial={repo} from={from} area={area} />
      ) : page === "escapes" ? (
        <LiveEscapes view="log" initial={repo} />
      ) : page === "possible" ? (
        <LiveEscapes view="possible" initial={repo} />
      ) : page === "escape-dashboard" ? (
        <LiveEscapes key={repo ?? ""} view="dashboard" initial={repo} />
      ) : page === "escape" ? (
        <LiveEscapes view="detail" id={id} />
      ) : page === "lessons" ? (
        <LiveLessons view="list" initial={repo} />
      ) : page === "lesson" ? (
        <LessonCardPage id={id} repo={repo} />
      ) : page === "lesson-add" ? (
        <LessonAddPage repo={repo} />
      ) : (
        <SkillProposalPage id={id} repo={repo} />
      )}
    </div>
  );
}
