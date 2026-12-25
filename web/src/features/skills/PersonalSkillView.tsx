import type { RefObject } from "react";
import { SkillDraftAction } from "./SkillDraftAction";
import { navigate, routeHref } from "../../product/state/route";
import { NarrowBack } from "../../product/ui/states";
import { StatusPill } from "../../ui/native";
import { AVAILABLE, EvidenceIds, lessonsWord, moment } from "../crew";
import type { AddedSkill } from "./crewSkills";

export function SkillsCrumbs({ current, projectId }: { current: string; projectId?: string }) {
  const backHref = routeHref({ name: "skills", projectId });
  return (
    <nav className="skills-crumbs" aria-label="Breadcrumb">
      <a
        href={backHref}
        onClick={(event) => {
          if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
          event.preventDefault();
          navigate({ name: "skills", projectId });
        }}
      >
        Skills
      </a>
      <span aria-hidden>/</span>
      <span aria-current="page">{current}</span>
    </nav>
  );
}

/**
 * One skill approved from Crew proposals, on its own page (KC9): what it does, where it came from
 * (approval time and source lesson evidence links), and a read-only SKILL.md viewer.
 */
export function PersonalSkillView({
  skill,
  heading,
  projectId,
}: {
  skill: AddedSkill;
  heading: RefObject<HTMLHeadingElement | null>;
  projectId?: string;
}) {
  const approvedMoment = skill.approvedAt ? moment(skill.approvedAt) : "";
  const addedLine = approvedMoment ? `Added by you · ${approvedMoment}` : "Added by you.";

  return (
    <section className="skills-page" aria-label="Skill">
      <header className="skills-heading skills-heading-detail">
        <SkillsCrumbs current={skill.name} projectId={projectId} />
        <div className="skills-heading-row">
          <NarrowBack to={{ name: "skills", projectId }} />
          <h1 ref={heading} tabIndex={-1} data-page-title>
            {skill.name}
          </h1>
          <span className="skills-subtitle">{`Personal · Added from ${lessonsWord(skill.lessons)} · All your projects`}</span>
          <SkillDraftAction name={skill.name} projectId={projectId} />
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
            Kept on the Lessons page as Added as skill and omitted from briefs while active.{" "}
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
                <StatusPill tone="idle" label="Read-only" />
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
