import { Book } from "lucide-react";
import { routeHref, type Route } from "../../product/state/route";
import { StatusPill } from "../../ui/native";
import { useSkills } from "./skillsStore";
import "./skillsNav.css";

/** The service catalog contains the built-in library, including optional skills. With no library there is no count. */
export function SkillsNav({ route, showHeader = true }: { route: Route; showHeader?: boolean }) {
  const catalog = useSkills();
  const count = catalog.data?.skills.length ?? 0;
  return (
    <div>
      {showHeader ? <div className="side-label">Tools</div> : null}
      <a className="nav-row" href={routeHref({ name: "skills" })} aria-current={route.name === "skills" ? "page" : undefined}>
        <Book size={15} strokeWidth={1.5} aria-hidden />
        <span className="nav-row-label">Skills</span>
        {count > 0 ? <StatusPill tone="idle" label={String(count)} className="skills-nav-count" /> : null}
      </a>
    </div>
  );
}
