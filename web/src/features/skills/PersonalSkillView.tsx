import type { RefObject } from "react";
import type { SkillSummary } from "../../generated/SkillSummary";
import { routeHref } from "../../product/state/route";
import { NarrowBack } from "../../product/ui/states";
import { Button } from "../../ui/controls";
import { AVAILABLE, EvidenceIds, lessonsWord, moment } from "../crew";
import type { AddedSkill } from "./crewSkills";

/**
 * One skill approved from Crew proposals, on its own page (KC9): what it does, where it came from
 * (approval time and source lesson evidence links), and a read-only SKILL.md viewer.
 */
export function PersonalSkillView({
  skill,
  heading,
  onStartThread,
}: {
  skill: AddedSkill;
  heading: RefObject<HTMLHeadingElement | null>;
  onStartThread(skill: SkillSummary): void;
}) {
  const summary: SkillSummary = { name: skill.name, category: "", description: skill.description, enabled: true };
  const approvedMoment = skill.approvedAt ? moment(skill.approvedAt) : "";
  const addedLine = approvedMoment ? `Added by you · ${approvedMoment}` : "Added by you.";

  return (
    <section className="skills-page" aria-label="Skill">
      <header className="skills-heading">
        <NarrowBack to={{ name: "skills" }} />
        <h1 ref={heading} tabIndex={-1} data-page-title>
          {skill.name}
        </h1>
        <span className="skills-subtitle">{`Personal · Added from ${lessonsWord(skill.lessons)} · All your projects`}</span>
        <div className="skills-actions">
          <Button tone="primary" onClick={() => onStartThread(summary)}>
            Use in a new thread
          </Button>
        </div>
      </header>
      <div className="skills-detail skills-detail-one">
        {skill.description ? (
          <section>
            <h2>What it does</h2>
            <p>{skill.description}</p>
          </section>
        ) : null}
        <section>
          <h2>Where it came from</h2>
          <p>{addedLine}</p>
          <p>
            The lessons stay on the Lessons page, marked Added as skill. While the skill exists they do not go into briefs.{" "}
            {AVAILABLE}
          </p>
          {skill.sourceLessons.length > 0 ? (
            <ul className="skills-source-lessons" aria-label="Source lessons">
              {skill.sourceLessons.map((source) => (
                <li className="skills-source-lesson" key={source.id}>
                  <a
                    className="skills-source-lesson-link"
                    href={routeHref({ name: "settings", section: "crew", crewPage: "lesson", id: source.id, repo: skill.repo.id })}
                  >
                    {source.id}
                  </a>
                  <span className="skills-source-evidence">
                    {source.evidence.length > 0 ? <EvidenceIds evidence={source.evidence} /> : "No evidence recorded"}
                  </span>
                </li>
              ))}
            </ul>
          ) : null}
        </section>
        {skill.skillText ? (
          <section aria-label="Files">
            <h2>Files</h2>
            <div className="skills-file">
              <div className="skills-file-head">
                <span className="skills-file-name">SKILL.md</span>
                <span className="skills-status skills-file-ro">Read-only</span>
              </div>
              <pre className="skills-file-body">
                <code>{skill.skillText}</code>
              </pre>
            </div>
          </section>
        ) : null}
      </div>
    </section>
  );
}
