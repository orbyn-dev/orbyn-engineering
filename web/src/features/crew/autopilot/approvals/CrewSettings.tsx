import { navigate, useRoute } from "../../../../product/state/route";
import { LiveCapacity } from "../../capacity/live/LiveCapacity";
import { LiveEscapeSettings } from "../../escape/live/LiveEscapeSettings";
import { LiveEscapes } from "../../escape/live/LiveEscapes";
import { AutonomyAreas } from "./AutonomyAreas";
import { AutonomyThresholds } from "./AutonomyThresholds";
import { LiveLessons } from "../../lessons/LiveLessons";
import { LessonAddPage } from "../../lessons/LessonAddPage";
import { LessonCardPage } from "../../lessons/LessonCardPage";
import { SkillProposalPage } from "../../lessons/proposals/SkillProposalPage";
import { CrewSettingsPage } from "../../settings/CrewSettingsPage";

/** Settings › Crew: main Crew settings page, plus its live sub-pages (Autopilot by area, thresholds, capacity, coverage, escapes and lessons). */
export function CrewSettingsSection() {
  const route = useRoute();
  const page = route.name === "settings" ? route.crewPage : undefined;
  const repo = route.name === "settings" ? route.repo : undefined;
  const id = route.name === "settings" ? route.id : undefined;
  const from = route.name === "settings" ? route.from : undefined;
  const area = route.name === "settings" ? route.area : undefined;
  if (!page) return (
    <CrewSettingsPage
      projectId={repo ?? ""}
      onProjectChange={(value) => navigate({ name: "settings", section: "crew", repo: value || undefined })}
    />
  );
  return (
    <div className="ap-stack">
      {page === "areas" ? (
        <AutonomyAreas />
      ) : page === "thresholds" ? (
        <AutonomyThresholds />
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
      ) : page === "escape-settings" ? (
        <LiveEscapeSettings />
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
